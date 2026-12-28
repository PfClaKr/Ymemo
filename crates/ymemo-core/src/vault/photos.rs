//! Photos on a memo: attaching them, laying them out, and the room one takes in the writing.

use anyhow::{bail, Result};
use ymemo_i18n::t;

use crate::{clamp_permille, clamp_width_em_milli, Attachment, Memo};

use super::doc::{delete_entry, entry_or_create, put_i64_if_changed, put_str_if_changed};
use super::Vault;

/// What [`Vault::remove_attachment`] took away: the photo as it was, and how many blank lines
/// of room were closed with it.
#[derive(Debug, Clone)]
pub struct RemovedPhoto {
    pub attachment: Attachment,
    pub rows: usize,
}

impl Vault {
    /// Attaches a photo: bytes go to the blob store, only the record is synced.
    ///
    /// The UI passes `width_px`/`height_px` so the core needs no image decoder — both UIs
    /// already have one. Pass 0 when unknown; the aspect ratio then falls back to 1:1.
    pub fn attach(
        &mut self,
        memo_id: &str,
        data: &[u8],
        name: &str,
        mime: &str,
        width_px: i64,
        height_px: i64,
    ) -> Result<Attachment> {
        // Picking a picture takes a while, and another device can delete the memo meanwhile.
        if self.store.get(memo_id)?.is_none() {
            bail!(t!("core.memo_not_found", id = memo_id));
        }
        let hash = self.blobs.put(data)?;
        let mut a = Attachment::new(memo_id, hash);
        a.name = name.to_string();
        a.mime = mime.to_string();
        a.width_px = width_px;
        a.height_px = height_px;
        // Offset from the photos already on this memo, so the new one is not dropped exactly
        // on top of the last and left unreachable.
        let placed = self.store.attachments_of(memo_id).map(|l| l.len()).unwrap_or(0);
        let (x, y) = crate::cascade_permille(placed);
        a.x_permille = x;
        a.y_permille = y;
        self.upsert_attachment(&a)?;
        Ok(a)
    }

    /// Inserts or updates an attachment; display-size changes go through here too.
    pub fn upsert_attachment(&mut self, a: &Attachment) -> Result<()> {
        let obj = entry_or_create(&mut self.doc, "attachments", &a.id)?;
        put_str_if_changed(&mut self.doc, &obj, "memo_id", &a.memo_id)?;
        put_str_if_changed(&mut self.doc, &obj, "hash", &a.hash)?;
        put_str_if_changed(&mut self.doc, &obj, "name", &a.name)?;
        put_str_if_changed(&mut self.doc, &obj, "mime", &a.mime)?;
        put_i64_if_changed(&mut self.doc, &obj, "width_px", a.width_px)?;
        put_i64_if_changed(&mut self.doc, &obj, "height_px", a.height_px)?;
        put_i64_if_changed(
            &mut self.doc,
            &obj,
            "width_em_milli",
            clamp_width_em_milli(a.width_em_milli),
        )?;
        put_i64_if_changed(&mut self.doc, &obj, "x_permille", clamp_permille(a.x_permille))?;
        put_i64_if_changed(&mut self.doc, &obj, "y_permille", clamp_permille(a.y_permille))?;
        put_str_if_changed(&mut self.doc, &obj, "mode", a.mode().as_stored())?;
        put_i64_if_changed(&mut self.doc, &obj, "anchor_line", a.anchor_line.max(0))?;
        put_i64_if_changed(&mut self.doc, &obj, "created_at", a.created_at)?;

        self.append_local_change()?;
        self.store.upsert_attachment(a)
    }

    /// Sets position and size together — one write, because dragging a photo's corner moves
    /// and resizes it at once and two writes would leave two revisions in the history.
    pub fn set_attachment_layout(
        &mut self,
        id: &str,
        x_permille: i64,
        y_permille: i64,
        width_em_milli: i64,
    ) -> Result<()> {
        let Some(mut a) = self.store.get_attachment(id)? else {
            bail!(t!("core.attachment_not_found", id = id));
        };
        a.x_permille = clamp_permille(x_permille);
        a.y_permille = clamp_permille(y_permille);
        a.width_em_milli = clamp_width_em_milli(width_em_milli);
        self.upsert_attachment(&a)
    }

    /// Puts a photo **into** the writing after `after_line` lines of it, opening `rows` blank
    /// lines to stand in. The line is counted in the body **as it is now**, the photo's own
    /// room included when it is already in the writing.
    ///
    /// The room really is blank lines in the memo. A note is one text box and a text box
    /// cannot have a hole in it — but it can have empty lines, and they behave the way the
    /// user already expects everything in a note to behave: write a paragraph above and the
    /// gap moves down with the rest, select across it, delete it if the picture is not wanted
    /// there any more.
    ///
    /// Both halves happen together, here rather than in a UI, so the phone and the desktop
    /// cannot disagree about what "in the writing" means — and so a photo can never end up
    /// pointing at a line of a body that was never given room for it.
    pub fn place_attachment_in_writing(
        &mut self,
        id: &str,
        after_line: i64,
        rows: usize,
    ) -> Result<()> {
        let Some(mut a) = self.store.get_attachment(id)? else {
            bail!(t!("core.attachment_not_found", id = id));
        };
        let Some(mut memo) = self.store.get(&a.memo_id)? else {
            bail!(t!("core.memo_not_found", id = a.memo_id));
        };
        let mut after_line = after_line.max(0);
        // Moving one that is already in the writing: take its old room back first, or every
        // move leaves a hole behind it.
        if a.mode() == crate::PhotoMode::Inline {
            let from = a.anchor_line.max(0);
            let gone = self.close_room(&mut memo, &a)?;
            if after_line > from {
                after_line = (after_line - gone as i64).max(from);
            }
        }
        let after_line = after_line.min(line_count(&memo.body) as i64);
        let after_line = self.below_room_at(&memo, id, after_line)?;
        memo.body = open_gap(&memo.body, after_line as usize, rows);
        self.shift_anchors(&memo.id, id, after_line, rows as i64)?;
        a.mode = crate::PHOTO_MODE_INLINE.to_string();
        a.anchor_line = after_line;
        self.upsert_attachment(&a)?;
        self.write_memo(&memo)
    }

    /// Fits the room of a photo in the writing to a new size: `was` and `now` are the rows it
    /// needs before and after. Blank lines the user left under it stay.
    pub fn resize_room(&mut self, id: &str, was: usize, now: usize) -> Result<()> {
        let Some(a) = self.store.get_attachment(id)? else {
            bail!(t!("core.attachment_not_found", id = id));
        };
        let Some(memo) = self.store.get(&a.memo_id)? else { return Ok(()) };
        if a.mode() != crate::PhotoMode::Inline || was == now {
            return Ok(());
        }
        let from = a.anchor_line.max(0);
        let others = self.others_in_writing(&memo.id, id)?;
        if others.iter().any(|o| o.anchor_line.max(0) == from) {
            return Ok(()); // whose lines they are cannot be told; see `close_room`
        }
        let below = others.iter().map(|o| o.anchor_line - from).filter(|n| *n > 0).min();
        let closed = close_gap(&memo.body, from as usize, below.map_or(usize::MAX, |n| n as usize));
        let have = memo.body.matches('\n').count() - closed.matches('\n').count();
        let rows = (have + now).saturating_sub(was).max(now);
        if rows == have {
            return Ok(());
        }
        self.place_attachment_in_writing(id, from, rows)
    }

    /// Takes a photo back out of the writing and closes the room it was standing in.
    pub fn take_attachment_out_of_writing(
        &mut self,
        id: &str,
        mode: crate::PhotoMode,
    ) -> Result<()> {
        let Some(mut a) = self.store.get_attachment(id)? else {
            bail!(t!("core.attachment_not_found", id = id));
        };
        if a.mode() == crate::PhotoMode::Inline {
            if let Some(mut memo) = self.store.get(&a.memo_id)? {
                self.close_room(&mut memo, &a)?;
                self.write_memo(&memo)?;
            }
        }
        a.mode = mode.as_stored().to_string();
        self.upsert_attachment(&a)
    }

    /// The other photos standing in a memo's writing.
    fn others_in_writing(&self, memo_id: &str, id: &str) -> Result<Vec<Attachment>> {
        let mut all = self.store.attachments_of(memo_id)?;
        all.retain(|o| o.id != id && o.mode() == crate::PhotoMode::Inline);
        Ok(all)
    }

    /// Closes the room `a` stands in and moves the photos below up with it; says how many
    /// lines went. A photo right under it keeps its own room: one run of blank lines is both.
    fn close_room(&mut self, memo: &mut Memo, a: &Attachment) -> Result<usize> {
        let from = a.anchor_line.max(0);
        let others = self.others_in_writing(&memo.id, &a.id)?;
        // On the very same line there is no telling whose lines they are, so they stay.
        if others.iter().any(|o| o.anchor_line.max(0) == from) {
            return Ok(0);
        }
        let below = others.iter().map(|o| o.anchor_line - from).filter(|n| *n > 0).min();
        let closed = close_gap(&memo.body, from as usize, below.map_or(usize::MAX, |n| n as usize));
        let gone = memo.body.matches('\n').count() - closed.matches('\n').count();
        memo.body = closed;
        self.shift_anchors(&memo.id, &a.id, from, -(gone as i64))?;
        Ok(gone)
    }

    /// `line`, or the line under the room of the photo it falls inside: opening a second room
    /// in the middle of one would draw the two pictures over each other.
    fn below_room_at(&self, memo: &Memo, id: &str, line: i64) -> Result<i64> {
        let mut line = line;
        for o in self.others_in_writing(&memo.id, id)? {
            let top = o.anchor_line.max(0);
            let blank = memo.body.lines().skip(top as usize).take_while(|l| l.trim().is_empty());
            let end = top + blank.count() as i64;
            if top < line && line < end {
                line = end;
            }
        }
        Ok(line)
    }

    /// Moves the photos at or below `line` by `by` lines, for room opened or closed there. Not
    /// read off the text the way an edit is: among blank lines a diff cannot tell which moved.
    fn shift_anchors(&mut self, memo_id: &str, id: &str, line: i64, by: i64) -> Result<()> {
        for mut o in self.others_in_writing(memo_id, id)? {
            if by != 0 && o.anchor_line >= line {
                o.anchor_line = (o.anchor_line + by).max(line);
                self.upsert_attachment(&o)?;
            }
        }
        Ok(())
    }

    /// Keeps every photo in a memo's writing pointing at the same words after an edit.
    ///
    /// A photo in the writing is drawn at the height of the lines above it, so if those lines
    /// change in number and the anchor does not, the picture and the room left for it drift
    /// apart — type a line at the top and the gap moves down while the photo stays. The edit
    /// is compared end to end, the way [`splice_changed_span`] compares one: what is identical
    /// at the front is untouched, so only a change that starts **above** a photo can move it,
    /// and then only by however many lines it added or took away.
    ///
    /// `except` is a photo being placed by the same edit, whose anchor is set on its own.
    pub(super) fn reanchor_attachments(
        &mut self,
        memo_id: &str,
        old: &str,
        new: &str,
        except: Option<&str>,
    ) -> Result<()> {
        if old == new {
            return Ok(());
        }
        let head = old
            .as_bytes()
            .iter()
            .zip(new.as_bytes())
            .take_while(|(a, b)| a == b)
            .count();
        // The line the change begins **on**, counted in line breaks rather than in lines:
        // "one\ntw" is two lines but the change is on line 1, and treating it as line 2 left
        // a photo anchored there standing still while a line was opened above it.
        //
        // Counted over the bytes, never over a slice: `head` is a byte count off a plain
        // comparison and lands in the middle of a Korean syllable as easily as between two,
        // and `&old[..head]` would panic there.
        let first_touched =
            old.as_bytes()[..head].iter().filter(|b| **b == b'\n').count() as i64;
        let moved = line_count(new) as i64 - line_count(old) as i64;
        // Where what is the same at the end begins again, in `new`.
        let tail = old.as_bytes()[head..]
            .iter()
            .rev()
            .zip(new.as_bytes()[head..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let written_to = new.len() - tail;
        for mut a in self.store.attachments_of(memo_id)? {
            if a.mode() != crate::PhotoMode::Inline || except == Some(a.id.as_str()) {
                continue;
            }
            let was = a.anchor_line;
            if was > first_touched {
                a.anchor_line = (was + moved).max(first_touched);
            }
            if blank_line(old, was) {
                a.anchor_line = below_written(new, a.anchor_line, written_to);
            }
            if a.anchor_line != was {
                self.upsert_attachment(&a)?;
            }
        }
        Ok(())
    }

    /// Removes a photo from its memo and hands back what it took, so the removal can be
    /// offered back the way a deleted memo is (see [`Vault::restore_attachment`]).
    ///
    /// A photo standing in the writing has its room closed with it — the blank lines it was
    /// given, as far as they are still blank. Leaving them behind put an unexplained gap in
    /// the note every time a picture was taken out of one.
    ///
    /// The history does not cover photos, which is why the snapshot exists at all: without it
    /// a stray tap on the remove button lost the picture for good.
    pub fn remove_attachment(&mut self, id: &str) -> Result<Option<RemovedPhoto>> {
        let Some(a) = self.store.get_attachment(id)? else {
            return Ok(None);
        };
        let mut rows = 0;
        if a.mode() == crate::PhotoMode::Inline {
            if let Some(mut memo) = self.store.get(&a.memo_id)? {
                rows = self.close_room(&mut memo, &a)?;
                if rows > 0 {
                    self.write_memo(&memo)?;
                }
            }
        }
        self.detach(id)?;
        Ok(Some(RemovedPhoto { attachment: a, rows }))
    }

    /// Puts back a photo [`Vault::remove_attachment`] took away, room and all. Written as an
    /// ordinary edit; the blob was never deleted, so the picture is simply there again.
    pub fn restore_attachment(&mut self, removed: &RemovedPhoto) -> Result<()> {
        let mut a = removed.attachment.clone();
        if a.mode() == crate::PhotoMode::Inline && removed.rows > 0 {
            // In as a floating photo first, then placed: placing is what opens the room, and
            // it re-reads the attachment from the store.
            let anchor = a.anchor_line;
            a.mode = String::new();
            self.upsert_attachment(&a)?;
            return self.place_attachment_in_writing(&a.id, anchor, removed.rows);
        }
        self.upsert_attachment(&a)
    }

    /// Detaches a photo. **The blob file stays** — no GC, other devices may still show it.
    pub fn detach(&mut self, id: &str) -> Result<()> {
        if delete_entry(&mut self.doc, "attachments", id)? {
            self.append_local_change()?;
        }
        self.store.delete_attachment(id)
    }

    /// Photo bytes. Errors while the blob has not synced yet; the UI shows a placeholder.
    pub fn attachment_bytes(&self, hash: &str) -> Result<Vec<u8>> {
        self.blobs.get(hash)
    }

    /// The photos on their own, for reading them away from the vault.
    pub(crate) fn blobs(&self) -> crate::blob::BlobStore {
        self.blobs.clone()
    }

    /// Whether the photo has arrived on this device.
    pub fn has_blob(&self, hash: &str) -> bool {
        self.blobs.has(hash)
    }
}

/// How many lines `body` holds. An empty body is no lines; a trailing newline does not open
/// one, so this counts the same way a person does.
pub(super) fn line_count(body: &str) -> usize {
    if body.is_empty() {
        return 0;
    }
    body.lines().count()
}

fn blank_line(body: &str, n: i64) -> bool {
    body.lines().nth(n.max(0) as usize).is_some_and(|l| l.trim().is_empty())
}

/// The first blank line from `line` on, past what was just written there (up to the byte
/// `written_to`): a photo standing on `line` would cover those words. `line` if there is none.
fn below_written(body: &str, line: i64, written_to: usize) -> i64 {
    let mut at = line;
    while line_offset(body, at.max(0) as usize) < written_to && !blank_line(body, at) {
        at += 1;
    }
    if blank_line(body, at) { at } else { line }
}

/// The byte offset where line `n` begins, or the end of `body` when there are fewer.
pub(super) fn line_offset(body: &str, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let mut seen = 0;
    for (i, b) in body.bytes().enumerate() {
        if b == b'\n' {
            seen += 1;
            if seen == n {
                return i + 1;
            }
        }
    }
    body.len()
}

/// Opens `rows` blank lines after `after_line` lines of `body`.
pub(super) fn open_gap(body: &str, after_line: usize, rows: usize) -> String {
    let at = line_offset(body, after_line);
    let mut out = String::with_capacity(body.len() + rows + 2);
    out.push_str(&body[..at]);
    // A gap at the very end of a note that does not end in one needs a newline of its own to
    // sit after, or the first blank line is really the end of the last line of writing.
    if at == body.len() && !body.is_empty() && !body.ends_with('\n') {
        out.push('\n');
    }
    for _ in 0..rows {
        out.push('\n');
    }
    out.push_str(&body[at..]);
    out
}

/// Closes the run of blank lines that begins after `after_line` lines of `body`, `most` at most.
///
/// Only the blank ones, and only the run that starts right there: if the user has written in
/// the room since, what they wrote stays and the picture simply has less of it.
pub(super) fn close_gap(body: &str, after_line: usize, most: usize) -> String {
    let at = line_offset(body, after_line);
    let rest = &body[at..];
    let kept: Vec<&str> = rest.split('\n').collect();
    let blanks = kept.iter().take_while(|l| l.trim().is_empty()).count();
    // `split` on a string that ends in a newline leaves a trailing empty piece which is not a
    // line of its own; never eat that, or closing a gap at the end swallows the line break.
    let blanks = blanks.min(kept.len().saturating_sub(1)).min(most);
    let mut out = String::with_capacity(body.len());
    out.push_str(&body[..at]);
    out.push_str(&kept[blanks..].join("\n"));
    out
}
