//! Files on a sticky: attaching what is not a picture, opening a copy of it, saving it out.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};
use ymemo_core::export::file_name;
use ymemo_core::vault::Vault;
use ymemo_core::{diag, AttachedFile};
use ymemo_i18n::t;

use crate::state::{touch, Ctx, APP};
use crate::{FileRow, StickyWindow};

use super::photos::{self, PhotoPick};

/// The files of one memo, as its sticky lists them.
pub(crate) fn rows(v: &Vault, memo_id: &str) -> Vec<FileRow> {
    let files = v.store().files_of(memo_id).unwrap_or_else(|e| {
        diag!("could not read the files: {e}");
        Vec::new()
    });
    let row = |f: AttachedFile| FileRow {
        missing: !v.has_blob(&f.hash),
        id: f.id.into(),
        name: crate::hangul::for_slint(&f.name).into(),
        size: size_text(f.size).into(),
    };
    files.into_iter().map(row).collect()
}

pub(crate) fn show(window: &StickyWindow, rows: Vec<FileRow>) {
    use slint::Model;
    // Left alone when nothing changed, so a merge does not take the row under the pointer.
    if window.get_files().iter().ne(rows.iter().cloned()) {
        window.set_files(ModelRc::new(VecModel::from(rows)));
    }
}

/// Reads the files of an open sticky again.
pub(super) fn refresh(ctx: &Ctx, memo_id: &str) {
    let Some(v) = ctx.vault_ref() else { return };
    let rows = rows(&v, memo_id);
    if let Some(entry) = ctx.stickies.borrow().get(memo_id) {
        show(&entry.window, rows);
    }
    crate::list::refresh_list(&v, &ctx.model, &ctx.collapsed.borrow(), &ctx.query.borrow());
}

/// "820 B", "12 KB", "3.4 MB". **As `sizeText` on the phone.**
fn size_text(bytes: i64) -> String {
    let kb = bytes as f64 / 1024.0;
    match bytes {
        ..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", kb.ceil()),
        _ => format!("{:.1} MB", kb / 1024.0),
    }
}

/// What was chosen for a note: a picture to draw on it, or any other file.
pub(super) enum Pick {
    Photo(PhotoPick),
    File { name: String, bytes: Vec<u8> },
}

/// (Worker thread) Reads a file off disk, or says why it cannot be taken. A picture that does
/// not open as one is still a file.
pub(super) fn read(path: &Path) -> Result<Pick, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
    let refused = |e: &dyn std::fmt::Display| {
        diag!("could not read the file: {e}");
        t!("msg.file_unreadable", name = name)
    };
    // Asked before it is read: a film dropped by mistake would be all of the memory.
    let about = std::fs::metadata(path).map_err(|e| refused(&e))?;
    if about.is_dir() {
        return Err(refused(&"a folder"));
    }
    if photos::looks_like_a_photo(path) {
        if let Ok(photo) = photos::read_photo(path) {
            return Ok(Pick::Photo(photo));
        }
    }
    ymemo_core::check_size(about.len()).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(path).map_err(|e| refused(&e))?;
    Ok(Pick::File { name, bytes })
}

/// Takes a file dragged onto a note, off the event loop: it is read, and a picture decoded.
pub(super) fn accept_dropped(memo_id: String, path: PathBuf) {
    std::thread::spawn(move || {
        let pick = read(&path);
        let _ = slint::invoke_from_event_loop(move || attach(&memo_id, pick));
    });
}

/// (Event loop) Puts what was chosen on the memo. Locked meanwhile, it is dropped rather than
/// written after locking.
pub(super) fn attach(memo_id: &str, pick: Result<Pick, String>) {
    let (name, bytes) = match pick {
        Ok(Pick::Photo(photo)) => return photos::attach_photo(memo_id, Ok(photo)),
        Ok(Pick::File { name, bytes }) => (name, bytes),
        Err(why) => return say_on(memo_id, why),
    };
    let ctx = APP.with(|a| a.borrow().as_ref().map(|app| app.ctx.clone()));
    let Some(ctx) = ctx else { return };
    let attached = {
        let Some(mut v) = ctx.vault_mut() else { return };
        v.attach_file(memo_id, &bytes, &name)
    };
    drop(bytes);
    ymemo_core::give_back_memory();
    if let Err(e) = attached {
        diag!("could not attach the file: {e}");
        crate::list::report_write_failure(&e);
        return say_on(memo_id, t!("msg.write_failed", error = e));
    }
    super::clear_notice(&ctx, memo_id);
    refresh(&ctx, memo_id);
}

/// Says something on the note itself, where the list may be closed.
pub(super) fn say_on(memo_id: &str, why: String) {
    APP.with(|a| {
        let app = a.borrow();
        let Some(app) = app.as_ref() else { return };
        let stickies = app.ctx.stickies.borrow();
        if let Some(entry) = stickies.get(memo_id) {
            entry.window.set_notice(crate::hangul::said(why));
        }
    });
}

/// Wires opening and saving; removing goes with the photos', whose undo bar it shares.
pub(super) fn wire(ctx: &Ctx, window: &StickyWindow, id: &str) {
    let saving = Arc::new(AtomicBool::new(false));
    {
        let (ctx, id, weak) = (ctx.clone(), id.to_string(), window.as_weak());
        window.on_open_file(move |file_id| {
            touch(&ctx);
            let Some((file, bytes)) = bytes_of(&ctx, &file_id) else { return };
            // Opening one of these runs it, and it may have come from anywhere.
            if runs(&file.name) {
                if let Some(w) = weak.upgrade() {
                    w.invoke_save_file(file_id);
                }
                return;
            }
            let opened = open_copy(&ctx.dir, &file, &bytes);
            ymemo_core::give_back_memory();
            if let Err(e) = opened {
                diag!("could not open the file: {e}");
                say_on(&id, t!("msg.file_not_opened", name = file.name));
            }
        });
    }
    let ctx = ctx.clone();
    window.on_save_file(move |file_id| {
        touch(&ctx);
        if saving.swap(true, Ordering::SeqCst) {
            return; // a dialog is already open
        }
        match bytes_of(&ctx, &file_id) {
            Some((file, bytes)) => {
                photos::save_bytes(file.memo_id, file.name, bytes, t!("ui.sticky_file_save"), saving.clone());
            }
            None => saving.store(false, Ordering::SeqCst),
        }
    });
}

fn bytes_of(ctx: &Ctx, file_id: &str) -> Option<(AttachedFile, Vec<u8>)> {
    let v = ctx.vault_ref()?;
    let file = v.store().get_file(file_id).ok().flatten()?;
    match v.attachment_bytes(&file.hash) {
        Ok(bytes) => Some((file, bytes)),
        Err(e) => {
            diag!("could not read the file: {e}");
            say_on(&file.memo_id, t!("msg.file_unreadable", name = file.name));
            None
        }
    }
}

/// Whether opening a file of this name runs it rather than showing it.
fn runs(name: &str) -> bool {
    const RUN: [&str; 40] = [
        "exe", "com", "bat", "cmd", "scr", "pif", "msi", "msp", "msix", "appx", "appinstaller", "ps1", "psm1",
        "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "cpl", "msc", "reg", "inf", "lnk", "url", "scf", "jar",
        "chm", "iso", "img", "vhd", "vhdx", "desktop", "sh", "run", "appimage", "py", "application", "settingcontent-ms",
    ];
    let name = file_name(name).to_lowercase();
    name.rsplit_once('.').is_some_and(|(_, ext)| RUN.contains(&ext))
}

/// Where plaintext copies of opened files stand until the vault is locked.
const OPENED: &str = "opened";

/// Writes a copy of a file for another program to read and hands it over. Read-only: what is
/// changed in it would not reach the memo, and is better refused than lost.
fn open_copy(dir: &Path, file: &AttachedFile, bytes: &[u8]) -> std::io::Result<()> {
    let own = dir.join(OPENED).join(&file.id);
    std::fs::create_dir_all(&own)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join(OPENED), std::fs::Permissions::from_mode(0o700))?;
    }
    let path = own.join(file_name(&file.name));
    // Opened before: the same bytes, and on Windows it may still be held.
    if !path.exists() {
        ymemo_core::fsutil::write_atomic_private(&path, bytes)?;
        let mut mode = std::fs::metadata(&path)?.permissions();
        mode.set_readonly(true);
        std::fs::set_permissions(&path, mode)?;
    }
    crate::update::open_url(&path.to_string_lossy())
}

/// Deletes the copies [`open_copy`] made: at the start, and when the vault is locked or the app
/// quits. One another program still holds on Windows stays until the next time.
pub(crate) fn clear_opened(dir: &Path) {
    let opened = dir.join(OPENED);
    for own in std::fs::read_dir(&opened).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(own.path()).into_iter().flatten().flatten() {
            #[cfg(windows)]
            if let Ok(mut mode) = file.metadata().map(|m| m.permissions()) {
                // Windows does not delete a read-only file.
                #[allow(clippy::permissions_set_readonly_false)]
                mode.set_readonly(false);
                let _ = std::fs::set_permissions(file.path(), mode);
            }
            if let Err(e) = std::fs::remove_file(file.path()) {
                diag!("an opened file stays behind for now: {e}");
            }
        }
        let _ = std::fs::remove_dir(own.path());
    }
    let _ = std::fs::remove_dir(&opened);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_people_say_them() {
        let said = [0, 820, 1024, 12_000, 1_048_575, 3_565_158].map(size_text);
        assert_eq!(said, ["0 B", "820 B", "1 KB", "12 KB", "1024 KB", "3.4 MB"]);
    }

    #[test]
    fn a_program_is_saved_and_not_started() {
        for name in ["a.exe", "a.pdf.EXE", "설치.msi", "a.exe. ", "x.desktop"] {
            assert!(runs(name), "{name}");
        }
        for name in ["a.pdf", "exe", "메모.txt", "a.xlsx"] {
            assert!(!runs(name), "{name}");
        }
    }

    #[test]
    fn an_unreadable_picture_is_still_a_file_and_a_huge_one_is_neither() {
        let dir = std::env::temp_dir().join(format!("ymemo-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("a.png");
        std::fs::write(&png, b"<html>").unwrap();
        assert!(matches!(read(&png), Ok(Pick::File { bytes, .. }) if bytes == b"<html>"));
        let huge = dir.join("film.mkv");
        std::fs::File::create(&huge).unwrap().set_len(ymemo_core::MAX_FILE_BYTES + 1).unwrap();
        assert!(read(&huge).is_err());
        assert!(read(&dir).is_err() && read(&dir.join("gone")).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn opened_copies_are_deleted() {
        let dir = std::env::temp_dir().join(format!("ymemo-opened-{}", std::process::id()));
        let own = dir.join(OPENED).join("id");
        std::fs::create_dir_all(&own).unwrap();
        let file = own.join("a.pdf");
        std::fs::write(&file, b"x").unwrap();
        let mut mode = std::fs::metadata(&file).unwrap().permissions();
        mode.set_readonly(true);
        std::fs::set_permissions(&file, mode).unwrap();
        clear_opened(&dir);
        assert!(!dir.join(OPENED).exists());
        clear_opened(&dir);
        std::fs::remove_dir_all(&dir).ok();
    }
}
