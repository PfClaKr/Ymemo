//! Starting Syncthing and merging on a timer.
//!
//! The transport itself lives in `ymemo_core::sync`; this is only the desktop lifecycle —
//! spawn the daemon at startup, then periodically merge other devices' logs into the UI.

use ymemo_core::diag;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, TimerMode};
use ymemo_core::sync::{SharedDevice, Syncthing};

use crate::list::refresh_list;
use crate::settings::Settings;
use crate::state::{Ctx, APP};
use crate::sticky::sticky_text;
use crate::{ListWindow, SharedDeviceRow};

/// Fixed id of the vault folder in Syncthing; the same on every device, so it is defined
/// once in the core and mobile uses that same constant.
pub(crate) use ymemo_core::sync::VAULT_FOLDER_ID as SYNC_FOLDER_ID;

/// Turns a core `SharedDevice` into a Slint row, falling back to the first 7 characters of
/// the device id when there is no name (Slint cannot slice strings).
pub(crate) fn to_shared_row(d: SharedDevice) -> SharedDeviceRow {
    let name = if d.name.is_empty() {
        format!("{}…", d.id.chars().take(7).collect::<String>())
    } else {
        d.name.clone()
    };
    SharedDeviceRow {
        id: d.id.into(),
        name: name.into(),
        connected: d.connected,
    }
}

/// (Re-)arms the periodic merge timer.
///
/// The interval is a setting, so saving settings re-arms it; `Timer::start` replaces the
/// existing schedule, so the same timer can be reused.
pub(crate) fn start_merge_timer(timer: &slint::Timer, ctx: &Ctx, list_weak: slint::Weak<ListWindow>) {
    let interval = Duration::from_secs(ctx.settings.borrow().merge_seconds.max(1) as u64);
    let ctx = ctx.clone();
    timer.start(TimerMode::Repeated, interval, move || {
        let typed = crate::sticky::being_typed(&ctx);
        crate::sticky::save_all_pending(&ctx);
        let Some(mut guard) = ctx.vault_mut() else { return };
        let v = &mut *guard;
        match v.rebuild() {
            // Nothing to carry into the windows, and redoing them cost a decode of every photo on
            // the desk each tick. Only a photo's own file can have come in, after its memo.
            Ok(false) => {
                for (id, entry) in ctx.stickies.borrow().iter() {
                    if !entry.window.get_photo_busy() && crate::sticky::photo_arrived(v, id) {
                        let photos = crate::sticky::split_photo_rows(v, id);
                        crate::sticky::set_photo_models(&entry.window, photos);
                        entry.window.window().request_redraw();
                    }
                }
            }
            Ok(true) => {
                // A merge can carry a device removal made somewhere else. Applying it here is
                // what makes the removal stick: every device drops the peer, so nobody is
                // left to introduce it back. See `RevokedDevice`.
                apply_revocations(&ctx, v);
                refresh_list(v, &ctx.model, &ctx.collapsed.borrow(), &ctx.query.borrow());
                // Force a repaint: the Windows software renderer does not repaint on a model
                // change alone, which makes a successful merge look like a failed sync.
                if let Some(w) = list_weak.upgrade() {
                    // The vault's name is in the document too, so another device renaming it
                    // arrives here like any other change.
                    let name = v.name();
                    if w.get_vault_title() != name.as_str() {
                        crate::list::set_vault_name(&w, &name);
                    }
                    w.window().request_redraw();
                }
                let mut gone = Vec::new();
                // Push remote changes into open stickies, except ones being edited.
                for (id, entry) in ctx.stickies.borrow().iter() {
                    if entry.dirty.get() {
                        continue;
                    }
                    match v.store().get(id) {
                        Ok(Some(m)) => {
                            let text = sticky_text(&m);
                            crate::sticky::set_markdown(&entry.window, m.markdown);
                            if entry.window.get_memo_text() != text.as_str() {
                                crate::sticky::set_body_text(&entry.window, &text);
                            }
                            crate::sticky::set_title(&entry.window, &crate::sticky::display_title(&m));
                            entry.window.set_sticky_color(m.color.into());
                            entry.window.set_sticky_opacity(m.opacity as f32);
                            entry.window.set_created_at(
                                crate::sticky::note_date(m.created_at).into(),
                            );
                            // Another device may have added, moved or resized a photo. The
                            // vault is passed straight in: it is already borrowed here, and
                            // going back through `ctx` for a second borrow is what used to
                            // kill the app on the first merge after a sticky was opened.
                            //
                            // Not while a photo is under the pointer, though: replacing the
                            // model rebuilds the items and the drag in progress would be
                            // dropped halfway — the same reason `dirty` protects the text.
                            if !entry.window.get_photo_busy() {
                                crate::sticky::set_photo_models(
                                    &entry.window,
                                    crate::sticky::split_photo_rows(v, id),
                                );
                            }
                            crate::sticky::files::show(&entry.window, crate::sticky::files::rows(v, id));
                            entry.window.window().request_redraw();
                        }
                        Ok(None) => gone.push(id.clone()),
                        Err(e) => diag!("could not read the memo: {e}"),
                    }
                }
                // Deleted elsewhere: closed for good, as its own × would. Only hidden, it kept
                // its photos in memory, and with no tray the app ran on with no window.
                for id in &gone {
                    // Except under the typing: the words go on, in a memo of their own.
                    if typed.contains(id) {
                        let (ctx, id) = (ctx.clone(), id.clone());
                        slint::Timer::single_shot(Duration::ZERO, move || crate::sticky::keep_typed(&ctx, &id));
                        continue;
                    }
                    crate::sticky::close_sticky(&ctx.stickies, id);
                }
                if !gone.is_empty() {
                    crate::sticky::quit_if_last_window(&ctx);
                }
            }
            Err(e) => diag!("merge failed: {e}"),
        }
    });
}

/// Tells the daemon about the removals the vault carries: peers on the list are dropped, one
/// off it again is woken, and a device that finds **itself** on it stops syncing. Best effort:
/// the removed device may never see the list, and only finds that nobody talks to it.
pub(crate) fn apply_revocations(ctx: &Ctx, vault: &ymemo_core::vault::Vault) {
    let guard = ctx.syncthing.borrow();
    let Some(st) = guard.as_ref() else { return };
    let revoked = match vault.revoked_devices() {
        Ok(list) => list,
        Err(e) => {
            diag!("could not read the removed devices: {e}");
            return;
        }
    };
    match vault.is_revoked_here() {
        Ok(true) => {
            // Removed from the vault by another device: stop carrying the folder. The memos
            // already here stay — a removal is not a remote wipe.
            if let Err(e) = st.remove_folder(SYNC_FOLDER_ID) {
                diag!("could not stop syncing after being removed from the vault: {e}");
            }
            return;
        }
        Ok(false) => {}
        Err(e) => diag!("could not tell whether this device was removed: {e}"),
    }
    let ids: Vec<String> = revoked.into_iter().map(|d| d.device_id).collect();
    match st.apply_revocations(SYNC_FOLDER_ID, &ids) {
        Ok(0) => {}
        Ok(n) => diag!("{n} change(s) made to follow the removed devices"),
        Err(e) => diag!("could not apply the removed devices: {e}"),
    }
}

/// Finds and starts syncthing, registering the vault directory as a shared folder. `None`
/// without a binary, in which case the app runs local-only.
pub(crate) fn start_syncthing(data_dir: &std::path::Path, vault_dir: &std::path::Path) -> Option<Syncthing> {
    let bin = Syncthing::find_binary()?;
    match Syncthing::spawn(&bin, &data_dir.join("syncthing")) {
        Ok(st) => {
            if let Err(e) = st.ensure_folder(SYNC_FOLDER_ID, "Ymemo Vault", vault_dir) {
                diag!("could not register the shared folder: {e}");
            }
            // For the peers paired before the app asked for introductions; a pairing made
            // since carries the flag already. Idempotent, so it costs nothing to repeat.
            if let Err(e) = st.ensure_introducers(SYNC_FOLDER_ID) {
                diag!("could not mark the peers as introducers: {e}");
            }
            Some(st)
        }
        Err(e) => {
            diag!("syncthing did not start, continuing without sync: {e}");
            None
        }
    }
}

/// How long the daemon stays up for a device that has yet to answer or to ask: long enough to
/// carry the code to it, after the pairing panel was last open.
const PAIRING_FOR: Duration = Duration::from_secs(30 * 60);

thread_local! {
    /// Whether a daemon is on its way up or down.
    static CHANGING: Cell<bool> = const { Cell::new(false) };
    /// When pairing was last under way; see [`PAIRING_FOR`].
    static PAIRING: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Starts the daemon beside the windows if there is a device to sync with, or a new one here
/// that is about to be linked. [`keep_running`] tries again if it does not come up.
pub(crate) fn start(ctx: &Ctx) {
    if !ctx.dir.join("vault").join("vault.json").exists() {
        PAIRING.set(Some(Instant::now()));
    }
    keep_running(ctx);
}

/// The pairing panel opened: the daemon has the code it shows.
pub(crate) fn start_for_pairing(ctx: &Ctx) {
    PAIRING.set(Some(Instant::now()));
    keep_running(ctx);
}

/// Whether pairing is under way, or was a moment ago.
pub(crate) fn is_pairing() -> bool {
    if crate::pairing::in_use() {
        PAIRING.set(Some(Instant::now()));
    }
    PAIRING.get().is_some_and(|at| at.elapsed() < PAIRING_FOR)
}

/// Whether there is anything for the daemon to do. With no other device it only took memory
/// and announced this one to the network, more of both than the app itself.
fn is_wanted(ctx: &Ctx) -> bool {
    is_pairing() || Syncthing::is_folder_shared(&ctx.dir.join("syncthing"), SYNC_FOLDER_ID)
}

/// Whether a daemon is on its way up or down: running perhaps, and not ours to talk to.
pub(crate) fn is_changing() -> bool {
    CHANGING.get()
}

/// Starts the daemon when it is wanted and not there, one that died included, and stops it when
/// no device is left to sync with.
pub(crate) fn keep_running(ctx: &Ctx) {
    if is_changing() {
        return;
    }
    let wanted = is_wanted(ctx);
    {
        let Ok(mut slot) = ctx.syncthing.try_borrow_mut() else { return };
        if slot.as_mut().is_some_and(Syncthing::has_exited) {
            diag!("syncthing is gone; starting it again");
            *slot = None;
        }
        match (slot.is_some(), wanted) {
            (true, false) => return stop(slot.take()),
            (false, true) if Syncthing::find_binary().is_some() => {}
            _ => return,
        }
    }
    CHANGING.set(true);
    let dir = ctx.dir.to_path_buf();
    std::thread::spawn(move || {
        let started = start_syncthing(&dir, &dir.join("vault"));
        let stay = started.is_some() && cfg!(target_os = "linux");
        let _ = slint::invoke_from_event_loop(move || restarted(started));
        // Linux signals the daemon when the thread that started it ends, not the process
        // (`PR_SET_PDEATHSIG`), so this one stays for as long as the app does.
        if stay {
            loop {
                std::thread::park();
            }
        }
    });
}

/// Shuts the daemon down on a thread of its own: it takes a second or more to go.
fn stop(daemon: Option<Syncthing>) {
    CHANGING.set(true);
    APP.with_borrow(|app| {
        if let Some(app) = app.as_ref() {
            crate::pairing::hide_own_code(&app.lock, &app.list);
        }
    });
    std::thread::spawn(move || {
        drop(daemon);
        let _ = slint::invoke_from_event_loop(|| {
            CHANGING.set(false);
            // The panel may have been opened meanwhile.
            APP.with_borrow(|app| app.iter().for_each(|app| keep_running(&app.ctx)));
        });
    });
}

/// The end of [`keep_running`], back on the UI thread. A failed start is tried again.
fn restarted(started: Option<Syncthing>) {
    CHANGING.set(false);
    APP.with(|a| {
        let app = a.borrow();
        let Some(app) = app.as_ref() else { return };
        let Some(st) = started else {
            app.lock.set_sync_available(false);
            app.list.set_sync_available(false);
            return;
        };
        crate::pairing::show_own_code(&st, &app.lock, &app.list);
        *app.ctx.syncthing.borrow_mut() = Some(st);
        apply_folder_settings(&app.ctx.syncthing, &app.ctx.settings.borrow());
        if let Some(v) = app.ctx.vault_ref() {
            apply_revocations(&app.ctx, &v);
        };
        crate::pairing::refresh_devices();
    });
}

/// Pushes the folder settings that live in Syncthing's config rather than ours: the watch
/// delay and rescan interval, and how long replaced files are kept. At startup — because
/// `ensure_folder` only configures a folder it had to create — and after every save.
pub(crate) fn apply_folder_settings(syncthing: &Rc<RefCell<Option<Syncthing>>>, s: &Settings) {
    let guard = syncthing.borrow();
    let Some(st) = guard.as_ref() else { return };
    if let Err(e) = st.set_folder_timing(SYNC_FOLDER_ID, s.watch_delay_seconds, s.rescan_seconds) {
        diag!("could not apply the sync timing: {e}");
    }
    // A safety net under the logs, not the memo history — see the core's docs.
    if let Err(e) = st.set_folder_versioning(SYNC_FOLDER_ID, s.keep_versions_days) {
        diag!("could not apply the version retention: {e}");
    }
}
