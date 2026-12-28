//! Photos on a sticky: laying them out, picking, dropping and saving them, and the
//! callbacks that move them about.

use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use ymemo_core::diag;
use ymemo_core::vault::{RemovedPhoto, Vault};
use ymemo_i18n::t;

use crate::state::{touch, Ctx, APP};
use crate::{PhotoRow, StickyWindow};

use super::{BODY_FONT_PX, save_memo, set_body_text, sticky_text};

/// The photos of one memo, split by how they sit: the ones lying on the writing first, then
/// the ones with a band of their own under it. Two models because the two are drawn in
/// different places, and Slint's `for` cannot skip a row — see `sticky.slint`.
///
/// Photos are ciphertext inside the vault, so they are decrypted and decoded **in memory** —
/// no plaintext ever reaches a temp file. A photo that has not synced yet, or that cannot be
/// decoded, is marked `missing` so the UI can say so; an empty gap would read as data loss.
pub(crate) fn split_photo_rows(v: &Vault, memo_id: &str) -> PhotoModels {
    let list = match v.store().attachments_of(memo_id) {
        Ok(l) => l,
        Err(e) => {
            diag!("could not read the attachments: {e}");
            return PhotoModels::default();
        }
    };
    note_shows(memo_id, list.iter().map(|a| a.hash.clone()).collect());
    // The writing, for the photos standing in it: each one is drawn at the height of the
    // lines above it, and only the toolkit can measure that, so the words go with the row.
    let body = v.store().get(memo_id).ok().flatten().map(|m| m.body).unwrap_or_default();

    let mut float = Vec::new();
    let mut flow = Vec::new();
    let mut in_writing = Vec::new();
    for a in list {
        match a.mode() {
            ymemo_core::PhotoMode::Flow => flow.push(a),
            ymemo_core::PhotoMode::Inline => in_writing.push(a),
            ymemo_core::PhotoMode::Float => float.push(a),
        }
    }
    PhotoModels {
        float: rows_of(v, float, ""),
        flow: rows_of(v, flow, ""),
        in_writing: in_writing
            .into_iter()
            .map(|a| {
                let prefix = lines_before(&body, a.anchor_line.max(0) as usize).to_string();
                let line = a.anchor_line.max(0) as i32;
                PhotoRow { line, ..rows_of(v, vec![a], &prefix).remove(0) }
            })
            .collect(),
    }
}

/// The three places a photo can be, each ready to hand to the window.
#[derive(Default)]
pub(crate) struct PhotoModels {
    /// Lying on the writing.
    pub float: Vec<PhotoRow>,
    /// In a band under it.
    pub flow: Vec<PhotoRow>,
    /// Standing in the writing itself.
    pub in_writing: Vec<PhotoRow>,
}

/// The first `n` lines of `body`, with no trailing newline.
///
/// This is what gets measured to find where a photo in the writing sits, so it has to be
/// exactly the text above it and nothing more — a stray newline here is a line of daylight
/// between the picture and the words it was put after.
pub(crate) fn lines_before(body: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    let mut seen = 0;
    for (i, b) in body.bytes().enumerate() {
        if b == b'\n' {
            seen += 1;
            if seen == n {
                return &body[..i];
            }
        }
    }
    body
}

pub(super) fn rows_of(v: &Vault, list: Vec<ymemo_core::Attachment>, prefix: &str) -> Vec<PhotoRow> {
    list.into_iter()
        .map(|mut a| {
            let image = photo_image(v, &a.hash, side_for(a.display_size(BODY_FONT_PX)));
            // Measured before its orientation was honoured: the two sides are swapped.
            if let Some(size) = image.as_ref().map(slint::Image::size) {
                let lying = a.width_px.cmp(&a.height_px);
                if lying.is_ne() && lying == size.height.cmp(&size.width) {
                    std::mem::swap(&mut a.width_px, &mut a.height_px);
                }
            }
            let (w, h) = a.display_size(BODY_FONT_PX);
            PhotoRow {
                id: a.id.into(),
                missing: image.is_none(),
                image: image.unwrap_or_default(),
                width_px: w as f32,
                height_px: h as f32,
                // A fraction, not a pixel offset: the note is whatever size the window is
                // right now, and Slint reapplies these on every resize without asking again.
                x_frac: ymemo_core::clamp_permille(a.x_permille) as f32 / 1000.0,
                y_frac: ymemo_core::clamp_permille(a.y_permille) as f32 / 1000.0,
                prefix: prefix.into(),
                line: 0,
            }
        })
        .collect()
}

thread_local! {
    static PHOTOS: RefCell<PhotoCache> = RefCell::new(PhotoCache::default());
}

/// Decoded photos, kept while an open note shows them. See [`photo_image`].
#[derive(Default)]
struct PhotoCache {
    /// Decoded image by content hash, and the longest side it was allowed.
    images: HashMap<String, (slint::Image, u32)>,
    /// The hashes each open note is showing, by memo id — what keeps an image alive.
    shown: HashMap<String, Vec<String>>,
    /// Each image as last resampled, by where its pixels are. See [`fitted_photo`].
    fitted: HashMap<usize, slint::Image>,
    /// Here, but not a picture this app can draw: not worth trying again.
    unreadable: HashSet<String>,
}

impl PhotoCache {
    fn drop_unshown(&mut self) {
        let live: HashSet<&String> = self.shown.values().flatten().collect();
        self.images.retain(|hash, _| live.contains(hash));
        self.unreadable.retain(|hash| live.contains(hash));
        let pixels: HashSet<usize> =
            self.images.values().filter_map(|(image, _)| pixels_of(image)).map(|p| p.as_bytes().as_ptr() as usize).collect();
        self.fitted.retain(|at, _| pixels.contains(at));
    }
}

/// A photo ready to draw, decrypted and decoded at most once while any open note shows it.
///
/// A note's photo rows are rebuilt routinely: every merge that brings anything in, every save
/// of a note with a photo standing in its writing. Each rebuild decrypted and decoded every
/// picture again — 370-490 ms of the UI thread per merge with four notes holding a phone-sized
/// photo, measured, whatever the merge was about. A blob never changes under its hash, so the
/// decoded image can be kept, and `slint::Image` shares its pixels: one the window is drawing
/// costs nothing more for being cached. One kept smaller than `side` is decoded again.
fn photo_image(v: &Vault, hash: &str, side: u32) -> Option<slint::Image> {
    if let Some((image, kept)) = PHOTOS.with(|c| c.borrow().images.get(hash).cloned()) {
        if kept >= side {
            return Some(image);
        }
    }
    if !v.has_blob(hash) {
        return None;
    }
    let Some(image) = v.attachment_bytes(hash).ok().and_then(|bytes| decode_image(&bytes, side)) else {
        PHOTOS.with(|c| c.borrow_mut().unreadable.insert(hash.to_string()));
        return None;
    };
    PHOTOS.with(|c| c.borrow_mut().images.insert(hash.to_string(), (image.clone(), side)));
    ymemo_core::give_back_memory();
    Some(image)
}

/// Whether a photo the note is showing as missing has come in since. The file is synced apart
/// from the memo, and usually after it, when there is nothing left to merge.
pub(crate) fn photo_arrived(v: &Vault, memo_id: &str) -> bool {
    PHOTOS.with(|c| {
        let c = c.borrow();
        let waits = |h: &&String| !c.images.contains_key(*h) && !c.unreadable.contains(*h);
        c.shown.get(memo_id).into_iter().flatten().filter(waits).any(|h| v.has_blob(h))
    })
}

/// Records which photos a note is about to show, and lets go of any no open note shows.
fn note_shows(memo_id: &str, hashes: Vec<String>) {
    PHOTOS.with(|c| {
        let mut c = c.borrow_mut();
        c.shown.insert(memo_id.to_string(), hashes);
        c.drop_unshown();
    });
}

/// A note closed: its photos are let go unless another open note shows them too. A full-size
/// decode is tens of megabytes, so the cache must not outlive the notes that asked for it.
pub(crate) fn forget_photos_of(memo_id: &str) {
    PHOTOS.with(|c| {
        let mut c = c.borrow_mut();
        c.shown.remove(memo_id);
        c.drop_unshown();
    });
}

/// Locked: every decoded photo goes. They are the plaintext of the vault's pictures, and a
/// locked vault leaves none of its contents behind.
pub(crate) fn forget_all_photos() {
    PHOTOS.with(|c| *c.borrow_mut() = PhotoCache::default());
}

/// The longest side, in pixels, a photo is kept at for drawing. One from a phone at full size
/// is 48 MB of pixels on a note a few hundred wide. Saving a photo writes the original.
const LONGEST_SIDE: u32 = 2048;
/// The same for a photo drawn small, as nearly every one is: 3 MB instead of 12.
const SMALL_SIDE: u32 = 1024;

/// How large to keep a photo drawn at this size (logical px), sharp on a screen at 200%.
fn side_for((w, h): (f64, f64)) -> u32 {
    if w.max(h) * 2.0 <= f64::from(SMALL_SIDE) { SMALL_SIDE } else { LONGEST_SIDE }
}

/// Decodes a picture the way up it was taken. Phones store the sensor's own rows and say in
/// the EXIF how to turn them, so without this a portrait photo lies on its side.
fn load_upright(bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    use image::ImageDecoder;
    let mut decoder =
        image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    Ok(picture)
}

/// Photo bytes to an RGBA8 Slint image no longer than `side`; `None` for an unsupported format.
pub(super) fn decode_image(bytes: &[u8], side: u32) -> Option<slint::Image> {
    let mut picture = load_upright(bytes).ok()?;
    if picture.width().max(picture.height()) > side {
        picture = picture.thumbnail(side, side);
    }
    let mut decoded = picture.into_rgba8();
    // Premultiplied, or resampling would mix in the colour behind see-through pixels.
    for image::Rgba([r, g, b, a]) in decoded.pixels_mut().filter(|p| p.0[3] < 255) {
        for c in [r, g, b] {
            *c = (u16::from(*c) * u16::from(*a) / 255) as u8;
        }
    }
    Some(to_slint(&decoded))
}

type Pixels = slint::SharedPixelBuffer<slint::Rgba8Pixel>;

fn to_slint(picture: &image::RgbaImage) -> slint::Image {
    let (w, h) = picture.dimensions();
    slint::Image::from_rgba8_premultiplied(Pixels::clone_from_slice(picture.as_raw(), w, h))
}

/// The pixels of an image [`decode_image`] made: shared, not copied.
fn pixels_of(image: &slint::Image) -> Option<Pixels> {
    image.to_rgba8_premultiplied()
}

/// `image` at `w` × `h` pixels, for the window's `PhotoFit`. The last size of each is kept:
/// the rows are rebuilt on every save of a note with a photo in its writing.
pub(super) fn fitted_photo(image: slint::Image, w: i32, h: i32) -> slint::Image {
    let (Ok(w), Ok(h)) = (u32::try_from(w), u32::try_from(h)) else { return image };
    let size = image.size();
    if w == 0 || h == 0 || size.width == 0 || (size.width, size.height) == (w, h) {
        return image;
    }
    let Some(pixels) = pixels_of(&image) else { return image };
    let at = pixels.as_bytes().as_ptr() as usize;
    let kept = PHOTOS.with(|c| c.borrow().fitted.get(&at).cloned());
    if let Some(kept) = kept.filter(|k| (k.size().width, k.size().height) == (w, h)) {
        return kept;
    }
    let source = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(size.width, size.height, pixels.as_bytes());
    let Some(source) = source else { return image };
    let fitted = to_slint(&if w < size.width {
        image::imageops::thumbnail(&source, w, h)
    } else {
        image::imageops::resize(&source, w, h, image::imageops::FilterType::Triangle)
    });
    PHOTOS.with(|c| {
        let mut c = c.borrow_mut();
        // Only beside its original: nothing would let go of it otherwise.
        if c.images.values().filter_map(|(image, _)| pixels_of(image)).any(|p| p.as_bytes().as_ptr() as usize == at) {
            c.fitted.insert(at, fitted.clone());
        }
    });
    fitted
}

/// Refills an open sticky's photo lists after an add, a resize, a mode change or a merge.
pub(crate) fn refresh_photos(ctx: &Ctx, memo_id: &str) {
    let rows = {
        let Some(guard) = ctx.vault_ref() else { return };
        let v = &*guard;
        split_photo_rows(v, memo_id)
    };
    if let Some(entry) = ctx.stickies.borrow().get(memo_id) {
        set_photo_models(&entry.window, rows);
    }
}

/// Hands both photo models to a sticky window; the two always change together.
pub(crate) fn set_photo_models(window: &StickyWindow, models: PhotoModels) {
    window.set_photos(slint::ModelRc::new(slint::VecModel::from(models.float)));
    window.set_flow_photos(slint::ModelRc::new(slint::VecModel::from(models.flow)));
    window.set_inline_photos(slint::ModelRc::new(slint::VecModel::from(models.in_writing)));
}

/// A photo chosen by the worker thread. Only `Send` values, since it crosses to the event loop.
pub(super) struct PhotoPick {
    bytes: Vec<u8>,
    name: String,
    mime: &'static str,
    width: i64,
    height: i64,
}

/// Opens the file dialog on a worker thread and sends only the chosen file back.
///
/// `rfd`'s synchronous API blocks waiting for the portal's answer on Linux (xdg-portal), so
/// calling it from the UI thread would freeze the event loop for as long as the dialog is
/// open — every other sticky, the merge timer and the idle timer with it. Picking and
/// decoding therefore happen on the worker and only the result comes back. `Ctx` is an `Rc`
/// and cannot cross threads, so the other side recovers it through `APP`.
///
/// `picking` keeps a second dialog from opening: the UI used to be frozen, so the attach
/// button could not be pressed twice; now it can.
pub(super) fn spawn_picker(memo_id: String, title: String, picking: Arc<AtomicBool>) {
    if picking.swap(true, Ordering::SeqCst) {
        return; // a dialog is already open
    }
    std::thread::spawn(move || {
        let path = rfd::FileDialog::new().set_title(&title).pick_file();
        let pick = path.map(|path| super::files::read(&path));
        let _ = slint::invoke_from_event_loop(move || {
            picking.store(false, Ordering::SeqCst);
            if let Some(pick) = pick {
                super::files::attach(&memo_id, pick);
            }
        });
    });
}

/// The picture types a note takes, whether it arrives through the dialog or off a drag.
///
/// Anything else goes under the writing as a file.
const PHOTO_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];

/// Whether a file is a picture this app can read, by its name.
pub(super) fn looks_like_a_photo(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|e| PHOTO_EXTENSIONS.contains(&e.as_str()))
}

/// (Worker thread) Reads a picture off disk and measures it, or says why it cannot be taken.
/// One that does not decode is refused: drawn, it would stay a frame saying the photo has
/// not arrived yet. It is kept as a file instead.
pub(super) fn read_photo(path: &Path) -> Result<PhotoPick, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
    let refused = |e: &dyn std::fmt::Display| {
        diag!("could not read the photo: {e}");
        t!("msg.photo_unreadable", name = name)
    };
    let bytes = std::fs::read(path).map_err(|e| refused(&e))?;
    // Measure the original size here; the core has no decoder.
    let (width, height) = load_upright(&bytes)
        .map(|img| (img.width() as i64, img.height() as i64))
        .map_err(|e| refused(&e))?;
    // A camera's `IMG_0001.JPG` as much as a `.jpg`.
    let extension = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    let mime = match extension.as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "",
    };
    Ok(PhotoPick { bytes, name, mime, width, height })
}

/// Writes a photo out to a file the user picks, on a worker thread.
///
/// The bytes are read here, on the event loop, and only they cross to the worker: the vault
/// is an `Rc` and cannot. The dialog itself blocks, for the same reason `spawn_picker`
/// exists — see its comment.
///
/// What is written is the file as it was attached, not the size it happens to be drawn at.
pub(super) fn save_photo(ctx: &Ctx, photo_id: &str, title: String, saving: Arc<AtomicBool>) {
    if saving.swap(true, Ordering::SeqCst) {
        return; // a dialog is already open
    }
    let picked = {
        ctx.vault_ref().and_then(|v| match v.store().get_attachment(photo_id) {
            Ok(Some(a)) => match v.attachment_bytes(&a.hash) {
                Ok(bytes) => Some((a.memo_id, a.name, bytes)),
                // Not on this device yet: there is nothing to write.
                Err(e) => {
                    diag!("could not read the photo to save it: {e}");
                    None
                }
            },
            _ => None,
        })
    };
    let Some((memo_id, name, bytes)) = picked else {
        saving.store(false, Ordering::SeqCst);
        return;
    };
    let name = if name.is_empty() { "photo.png".to_string() } else { name };
    save_bytes(memo_id, name, bytes, title, saving);
}

/// Asks where to put `bytes` and writes them there, on a worker thread; says so on the note
/// when that failed.
pub(super) fn save_bytes(memo_id: String, name: String, bytes: Vec<u8>, title: String, saving: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let chosen = rfd::FileDialog::new()
            .set_title(&title)
            .set_file_name(ymemo_core::export::file_name(&name))
            .save_file();
        let failed = chosen.and_then(|path| ymemo_core::fsutil::write_atomic(&path, &bytes).err());
        let _ = slint::invoke_from_event_loop(move || {
            saving.store(false, Ordering::SeqCst);
            let Some(e) = failed else { return };
            diag!("could not save the file: {e}");
            super::files::say_on(&memo_id, t!("msg.write_failed", error = e));
        });
    });
}

/// (Event loop) Attaches the chosen photo to the vault and redraws the sticky.
///
/// The idle auto-lock may have fired while the dialog was open; without a vault the photo is
/// dropped silently, rather than written after locking.
pub(super) fn attach_photo(memo_id: &str, pick: Result<PhotoPick, String>) {
    let ctx = APP.with(|a| a.borrow().as_ref().map(|app| app.ctx.clone()));
    let Some(ctx) = ctx else { return };
    // On the note, where the photo was put: the list is often closed.
    let say = |why: String| {
        if let Some(entry) = ctx.stickies.borrow().get(memo_id) {
            entry.window.set_notice(crate::hangul::said(why));
        }
    };
    let pick = match pick {
        Ok(pick) => pick,
        Err(why) => return say(why),
    };
    let attached = {
        let Some(mut guard) = ctx.vault_mut() else { return };
        let v = &mut *guard;
        v.attach(memo_id, &pick.bytes, &pick.name, pick.mime, pick.width, pick.height)
    };
    let photo = match attached {
        Ok(photo) => photo,
        Err(e) => {
            diag!("could not attach the photo: {e}");
            crate::list::report_write_failure(&e);
            return say(t!("msg.write_failed", error = e));
        }
    };
    super::clear_notice(&ctx, memo_id);
    refresh_photos(&ctx, memo_id);
    let window = ctx.stickies.borrow().get(memo_id).map(|entry| entry.window.clone_strong());
    if let Some(w) = window {
        put_among_the_words(&ctx, &w, &photo);
    }
}

/// A new photo on a note with writing goes into it, at the caret or else at the end, and is
/// scrolled to. Left where a photo lands on an empty note, it covered the first lines.
fn put_among_the_words(ctx: &Ctx, w: &StickyWindow, photo: &ymemo_core::Attachment) {
    let text = w.get_memo_text();
    if text.trim().is_empty() {
        return;
    }
    // No wider than the note: its room is as tall as the stored width makes it, and on a note
    // of the usual size that was blank lines under the picture.
    let fits = (f64::from(w.get_body_text_width()) / BODY_FONT_PX * 1000.0) as i64;
    if fits < photo.width_em_milli {
        if let Some(mut v) = ctx.vault_mut() {
            if let Err(e) = v.set_attachment_layout(&photo.id, photo.x_permille, photo.y_permille, fits) {
                diag!("could not fit the photo to the note: {e}");
            }
        }
    }
    // Zero is also what a caret that was never put anywhere reads as.
    if w.get_caret_byte() <= 0 {
        w.invoke_select_body(text.len() as i32, text.len() as i32);
    }
    let after = line_for_caret(&text, w.get_caret_byte().max(0) as usize) as usize;
    let below: usize = text.split('\n').skip(after).map(|line| line.len() + 1).sum();
    w.invoke_set_photo_flow(photo.id.as_str().into(), true);
    let under = (w.get_memo_text().len() + 1).saturating_sub(below.max(1)) as i32;
    w.invoke_select_body(under, under);
}

/// Which line a picture goes on when the caret is at byte offset `at`.
///
/// Where the caret is, meaning: **on its own line, under whatever the caret sits after.** With
/// the caret at the end of a line that is the line below — somebody who has just written a
/// line and reached for a picture wants it under what they wrote, not above it. With the
/// caret at the start of one — which is where pressing return leaves it — that is the line
/// itself, so the empty line just made is the room rather than a blank line above the room.
/// Both are how people arrive here and the two rules disagree, which is why this is not
/// simply a count of line breaks.
pub(super) fn line_for_caret(body: &str, at: usize) -> i64 {
    let at = at.min(body.len());
    let bytes = body.as_bytes();
    let breaks = bytes[..at].iter().filter(|b| **b == b'\n').count() as i64;
    let at_line_start = at == 0 || bytes[at - 1] == b'\n';
    if at_line_start {
        breaks
    } else {
        breaks + 1
    }
}

/// How many blank lines a photo needs to stand in, at this note's line height.
///
/// Rounded **up**, so the room is never shorter than the picture: a line of writing peeping
/// out from under a photo reads as a bug, where a sliver of blank paper reads as spacing.
pub(super) fn rows_for_photo(v: &Vault, photo_id: &str, line_height: f32) -> usize {
    let Ok(Some(a)) = v.store().get_attachment(photo_id) else { return 1 };
    let (_, h) = a.display_size(BODY_FONT_PX);
    if line_height <= 0.0 {
        return 1;
    }
    ((h as f32 / line_height).ceil() as usize).max(1)
}

/// Wires the photo callbacks of one sticky.
pub(super) fn wire(ctx: &Ctx, window: &StickyWindow, id: &str) {
    wire_attach(ctx, window, id);
    wire_place(ctx, window, id);
    wire_remove(ctx, window, id);
    wire_save(ctx, window);
    wire_flow(ctx, window, id);
}

/// Attach: pick a photo or a file from the file dialog, which runs on a worker thread.
fn wire_attach(ctx: &Ctx, window: &StickyWindow, id: &str) {
    let ctx = ctx.clone();
    let id = id.to_string();
    let picking = Arc::new(AtomicBool::new(false));
    window.on_add_photo(move || {
        touch(&ctx);
        spawn_picker(id.clone(), t!("ui.sticky_attach"), picking.clone());
    });
}

/// Move and resize in one write, once the pointer is released. The width crosses as
/// pixels and is stored in em, so mobile shows the same proportion of a line of text; the
/// position crosses as a fraction and is stored as one, so it lands on the same part of a
/// phone screen as of this sticky.
fn wire_place(ctx: &Ctx, window: &StickyWindow, id: &str) {
    let ctx = ctx.clone();
    let id = id.to_string();
    let weak = window.as_weak();
    window.on_place_photo(move |photo_id, x_frac, y_frac, width_px| {
        touch(&ctx);
        let Some(w) = weak.upgrade() else { return };
        // The room of one in the writing changes in what is stored; see `wire_flow`.
        if !saved_first(&ctx, &w, &id) {
            return;
        }
        {
            let Some(mut guard) = ctx.vault_mut() else { return };
            let v = &mut *guard;
            let em_milli = (width_px as f64 / BODY_FONT_PX * 1000.0).round() as i64;
            let line = w.get_body_line_height();
            let was = rows_for_photo(v, photo_id.as_str(), line);
            let placed = v.set_attachment_layout(
                photo_id.as_str(),
                (x_frac as f64 * 1000.0).round() as i64,
                (y_frac as f64 * 1000.0).round() as i64,
                em_milli,
            );
            let now = rows_for_photo(v, photo_id.as_str(), line);
            if let Err(e) = placed.and_then(|()| v.resize_room(photo_id.as_str(), was, now)) {
                diag!("could not move the photo: {e}");
                crate::list::report_write_failure(&e);
            }
        }
        reload_body(&ctx, &w, &id);
        refresh_photos(&ctx, &id);
    });
}

/// Detach a photo. The blob file stays — another device may still be showing it.
fn wire_remove(ctx: &Ctx, window: &StickyWindow, id: &str) {
    // The one removal this note can still take back, and the timer that withdraws the offer.
    // Per note, like the bar that shows it; a second removal replaces the first.
    let last: Rc<RefCell<Option<Removed>>> = Rc::new(RefCell::new(None));
    let expiry = Rc::new(slint::Timer::default());
    {
        let ctx = ctx.clone();
        let id = id.to_string();
        let weak = window.as_weak();
        let last = last.clone();
        let expiry = expiry.clone();
        window.on_remove_photo(move |photo_id| {
            touch(&ctx);
            let Some(w) = weak.upgrade() else { return };
            // A photo in the writing takes its room with it, and the room is closed in what
            // is **stored**: save what is on screen first, as moving one in or out does.
            if !saved_first(&ctx, &w, &id) {
                return;
            }
            let removed = {
                let Some(mut guard) = ctx.vault_mut() else { return };
                match guard.remove_attachment(photo_id.as_str()) {
                    Ok(removed) => removed,
                    Err(e) => {
                        diag!("could not remove the photo: {e}");
                        crate::list::report_write_failure(&e);
                        None
                    }
                }
            };
            reload_body(&ctx, &w, &id);
            refresh_photos(&ctx, &id);
            let Some(removed) = removed else { return };
            offer_undo(&w, &last, &expiry, Removed::Photo(removed));
        });
    }
    {
        let ctx = ctx.clone();
        let id = id.to_string();
        let weak = window.as_weak();
        let last = last.clone();
        let expiry = expiry.clone();
        window.on_remove_file(move |file_id| {
            touch(&ctx);
            let removed = {
                let Some(mut guard) = ctx.vault_mut() else { return };
                guard.remove_file(file_id.as_str())
            };
            super::files::refresh(&ctx, &id);
            let Some(w) = weak.upgrade() else { return };
            match removed {
                Ok(Some(file)) => offer_undo(&w, &last, &expiry, Removed::File(file)),
                Ok(None) => {}
                Err(e) => {
                    diag!("could not remove the file: {e}");
                    crate::list::report_write_failure(&e);
                }
            }
        });
    }
    let ctx = ctx.clone();
    let id = id.to_string();
    let weak = window.as_weak();
    window.on_undo_photo(move || {
        touch(&ctx);
        let Some(w) = weak.upgrade() else { return };
        let Some(removed) = last.borrow().clone() else { return };
        if !saved_first(&ctx, &w, &id) {
            return;
        }
        {
            let Some(mut guard) = ctx.vault_mut() else { return };
            // The offer stands: this is the only copy left, and can be tried again.
            let restored = match &removed {
                Removed::Photo(photo) => guard.restore_attachment(photo),
                Removed::File(file) => guard.restore_file(file),
            };
            if let Err(e) = restored {
                diag!("could not put it back: {e}");
                crate::list::report_write_failure(&e);
                return;
            }
        }
        last.borrow_mut().take();
        expiry.stop();
        w.set_photo_undo(false);
        reload_body(&ctx, &w, &id);
        refresh_photos(&ctx, &id);
        super::files::refresh(&ctx, &id);
    });
}

/// What was last taken off a note, for its undo bar.
#[derive(Clone)]
enum Removed {
    Photo(RemovedPhoto),
    File(ymemo_core::AttachedFile),
}

/// Offers `removed` back for a while.
fn offer_undo(w: &StickyWindow, last: &Rc<RefCell<Option<Removed>>>, expiry: &slint::Timer, removed: Removed) {
    w.set_undo_said(crate::hangul::said(match &removed {
        Removed::Photo(_) => t!("ui.sticky_photo_removed"),
        Removed::File(_) => t!("ui.sticky_file_removed"),
    }));
    *last.borrow_mut() = Some(removed);
    w.set_photo_undo(true);
    let (weak, last) = (w.as_weak(), last.clone());
    expiry.start(slint::TimerMode::SingleShot, PHOTO_UNDO_FOR, move || {
        last.borrow_mut().take();
        if let Some(w) = weak.upgrade() {
            w.set_photo_undo(false);
        }
    });
}

/// How long a removed photo is offered back. Shorter than the list's undo: this bar sits over
/// the bottom of the note, where the writing is.
const PHOTO_UNDO_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// Saves what is on the note before the core changes the body underneath. False when that
/// failed: showing the stored body then would lose what was typed, so nothing is changed.
fn saved_first(ctx: &Ctx, w: &StickyWindow, id: &str) -> bool {
    let saved = save_memo(ctx, id, w.get_memo_text().as_str());
    if !saved {
        refresh_photos(ctx, id);
    }
    saved
}

/// Puts the stored body back into the note after the core changed it underneath — a room
/// opened or closed. `refresh_photos` only carries the pictures.
fn reload_body(ctx: &Ctx, w: &StickyWindow, id: &str) {
    let memo = ctx.vault_ref().and_then(|v| v.store().get(id).ok().flatten());
    if let Some(memo) = memo {
        set_body_text(w, &sticky_text(&memo));
    }
}

/// Write a photo out to a file the user picks.
fn wire_save(ctx: &Ctx, window: &StickyWindow) {
    let ctx = ctx.clone();
    let saving = Arc::new(AtomicBool::new(false));
    window.on_save_photo(move |photo_id| {
        touch(&ctx);
        save_photo(&ctx, photo_id.as_str(), t!("ui.sticky_photo_save"), saving.clone());
    });
}

/// Move a photo between lying on the writing and standing **in** it.
///
/// In goes to the caret — the one place the user has actually pointed at — and opens as
/// many blank lines as the picture is tall. Out closes them again. Both halves are one
/// call into the vault so the memo and the photo can never disagree about where the room
/// is; see `place_attachment_in_writing`.
fn wire_flow(ctx: &Ctx, window: &StickyWindow, id: &str) {
    let ctx = ctx.clone();
    let id = id.to_string();
    let weak = window.as_weak();
    window.on_set_photo_flow(move |photo_id, into_writing| {
        touch(&ctx);
        let Some(w) = weak.upgrade() else { return };
        // What is on the note is newer than what is stored until the debounce fires, and
        // the room is opened in what is **stored** — so without this the gap is cut into
        // an older version of the writing and the pending save then closes it again,
        // leaving the photo anchored to a line nobody made room for. A save with nothing
        // to save costs nothing.
        if !saved_first(&ctx, &w, &id) {
            return;
        }
        {
            let Some(mut guard) = ctx.vault_mut() else { return };
            let v = &mut *guard;
            let res = if into_writing {
                let body = v.store().get(&id).ok().flatten().map(|m| m.body).unwrap_or_default();
                let after_line = line_for_caret(&body, w.get_caret_byte().max(0) as usize);
                let rows = rows_for_photo(v, photo_id.as_str(), w.get_body_line_height());
                v.place_attachment_in_writing(photo_id.as_str(), after_line, rows)
            } else {
                v.take_attachment_out_of_writing(
                    photo_id.as_str(),
                    ymemo_core::PhotoMode::Float,
                )
            };
            if let Err(e) = res {
                diag!("could not change how the photo sits: {e}");
                crate::list::report_write_failure(&e);
            }
        }
        // The body changed under the note, so the field has to be told; `refresh_photos`
        // only carries the pictures.
        let memo = ctx.vault_ref().and_then(|v| v.store().get(&id).ok().flatten());
        if let Some(memo) = memo {
            set_body_text(&w, &sticky_text(&memo));
        }
        refresh_photos(&ctx, &id);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A photo off a phone: upright whatever way the sensor was held, and known for a JPEG
    /// by a name in capitals.
    #[test]
    fn a_phone_photo_is_upright_and_has_a_type() {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&[128; 40 * 20 * 3], 40, 20, image::ExtendedColorType::Rgb8)
            .unwrap();
        // EXIF orientation 6, "turn a quarter clockwise", right after the start marker.
        let tiff = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let mut app1 = vec![0xff, 0xe1];
        app1.extend_from_slice(&(tiff.len() as u16 + 2).to_be_bytes());
        app1.extend_from_slice(tiff);
        jpeg.splice(2..2, app1);

        let path = std::env::temp_dir().join(format!("ymemo-photo-{}.JPG", std::process::id()));
        std::fs::write(&path, &jpeg).unwrap();
        let pick = read_photo(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!((pick.width, pick.height), (20, 40));
        assert_eq!(pick.mime, "image/jpeg");
    }

    /// Attached, it stood on the note as a photo that had not arrived yet, for good.
    #[test]
    fn a_file_that_is_no_picture_is_refused() {
        let path = std::env::temp_dir().join(format!("ymemo-no-photo-{}.png", std::process::id()));
        assert!(read_photo(&path).is_err());
        std::fs::write(&path, b"<html>404</html>").unwrap();
        let refused = read_photo(&path).is_err();
        std::fs::remove_file(&path).ok();
        assert!(refused);
    }

    /// What a phone's gallery hands over besides JPEG: each was "missing" on the desktop.
    #[test]
    fn pictures_saved_from_the_web_are_drawn() {
        let picture = image::DynamicImage::ImageRgba8(image::RgbaImage::new(6, 4));
        for format in [image::ImageFormat::WebP, image::ImageFormat::Gif, image::ImageFormat::Png] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            picture.write_to(&mut bytes, format).unwrap();
            let size = decode_image(bytes.get_ref(), LONGEST_SIDE).expect("decoded").size();
            assert_eq!((size.width, size.height), (6, 4), "{format:?}");
        }
    }

    /// The renderer drops pixels to make a picture smaller, so it is averaged down first.
    #[test]
    fn a_photo_is_averaged_down_to_the_size_it_is_drawn_at() {
        let stripes = image::RgbaImage::from_fn(400, 200, |x, _| {
            image::Rgba(if x % 2 == 0 { [255, 255, 255, 255] } else { [255, 0, 0, 0] })
        });
        let mut png = std::io::Cursor::new(Vec::new());
        stripes.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let whole = decode_image(png.get_ref(), LONGEST_SIDE).expect("decoded");

        let small = fitted_photo(whole.clone(), 100, 50);
        assert_eq!((small.size().width, small.size().height), (100, 50));
        for p in pixels_of(&small).unwrap().as_slice() {
            assert!((120..=135).contains(&p.a) && p.r == p.g && p.g == p.b, "{p:?}");
        }
        assert_eq!(fitted_photo(whole.clone(), 700, 350).size().width, 700);
        assert_eq!(fitted_photo(whole, 0, -1).size().width, 400);
    }

    /// The memo comes first and its photo's file later: the note has to notice the file.
    #[test]
    fn a_photo_that_comes_in_after_its_memo_is_noticed_once() {
        let dir = std::env::temp_dir().join(format!("ymemo-late-photo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = ymemo_core::Store::open_in_memory().unwrap();
        let mut v = Vault::create(&dir, b"pw", store).unwrap();
        let memo = ymemo_core::Memo::new("", "words");
        v.upsert(&memo).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(6, 4).write_to(&mut png, image::ImageFormat::Png).unwrap();
        for (bytes, drawn) in [(png.into_inner(), true), (b"not a picture".to_vec(), false)] {
            let photo = v.attach(&memo.id, &bytes, "p.png", "image/png", 6, 4).unwrap();
            let file = dir.join("blobs").join(format!("{}.ymblob", photo.hash));
            let away = dir.join("away");
            std::fs::rename(&file, &away).unwrap();
            assert!(split_photo_rows(&v, &memo.id).float.iter().any(|p| p.missing));
            assert!(!photo_arrived(&v, &memo.id));

            std::fs::rename(&away, &file).unwrap();
            assert!(photo_arrived(&v, &memo.id));
            let rows = split_photo_rows(&v, &memo.id).float;
            assert_eq!(rows.iter().all(|p| !p.missing), drawn);
            assert!(!photo_arrived(&v, &memo.id), "drawn or given up on, not tried every tick");
        }
        forget_photos_of(&memo.id);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_large_picture_is_kept_no_larger_than_a_note_can_show() {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&vec![128; 4000 * 1000 * 3], 4000, 1000, image::ExtendedColorType::Rgb8)
            .unwrap();
        for (side, kept) in [(LONGEST_SIDE, (2048, 512)), (SMALL_SIDE, (1024, 256))] {
            let size = decode_image(&jpeg, side).expect("decoded").size();
            assert_eq!((size.width, size.height), kept);
        }

        let dir = std::env::temp_dir().join(format!("ymemo-large-photo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut v = Vault::create(&dir, b"pw", ymemo_core::Store::open_in_memory().unwrap()).unwrap();
        let memo = ymemo_core::Memo::new("", "words");
        v.upsert(&memo).unwrap();
        // As a version that did not turn photos upright measured it.
        let photo = v.attach(&memo.id, &jpeg, "p.jpg", "image/jpeg", 1000, 4000).unwrap();
        let drawn = |v: &Vault| split_photo_rows(v, &memo.id).float.remove(0);
        for (em, side) in [(8_000, SMALL_SIDE), (60_000, LONGEST_SIDE), (8_000, LONGEST_SIDE)] {
            v.set_attachment_layout(&photo.id, 0, 0, em).unwrap();
            let row = drawn(&v);
            assert_eq!(row.image.size().width, side, "{em}");
            assert_eq!(row.width_px, row.height_px * 4.0);
        }
        forget_photos_of(&memo.id);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Where a picture lands for a given caret: under what the caret sits after.
    #[test]
    fn a_picture_goes_on_the_line_under_what_the_caret_sits_after() {
        let body = "one\ntwo\nthree";
        // Caret at the end of a line: the picture goes below that line.
        assert_eq!(line_for_caret(body, 3), 1, "end of \"one\"");
        assert_eq!(line_for_caret(body, 7), 2, "end of \"two\"");
        // Mid-line counts as being on that line, so still below it.
        assert_eq!(line_for_caret(body, 5), 2, "inside \"two\"");
        // Caret at the start of a line — where return leaves it — is that line itself.
        assert_eq!(line_for_caret(body, 0), 0, "very start");
        assert_eq!(line_for_caret(body, 4), 1, "start of \"two\"");
        assert_eq!(line_for_caret(body, 8), 2, "start of \"three\"");
        // A caret past the end, or on a body that has never been in, lands at the end.
        assert_eq!(line_for_caret(body, 999), 3);
        assert_eq!(line_for_caret("", 0), 0);
        // After a return at the end of the note: the empty line made is the room.
        assert_eq!(line_for_caret("one\n", 4), 1);
    }
}
