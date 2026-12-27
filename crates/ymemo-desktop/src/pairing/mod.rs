//! UI side of device linking: registering pairing codes, answering the requests that come
//! back, rendering QRs and sizing the pairing panel. The code format and LAN discovery live
//! in the core (`ymemo_core::pairing`, `ymemo_core::lan_pair`).
//!
//! Linking is two halves and this file owns both of them:
//!
//! - **Asking.** Entering or scanning another device's code registers it and starts dialling.
//!   Nothing syncs yet, so the panel switches to a waiting state showing the verification
//!   code (`pair-waiting-code`) until that device answers.
//! - **Answering.** A device that scanned *our* code turns up in
//!   [`Syncthing::pending_devices`], and [`ApproveWindow`] asks whether to let it in. It is a
//!   window of its own because the app lives in the tray: a request that only appeared inside
//!   the pairing panel would go unseen by anyone who had closed it.

use slint::{ComponentHandle, LogicalSize, SharedString, TimerMode};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use ymemo_core::diag;
use ymemo_core::{lan_pair, pairing, pairing::PairingCode, sync::Syncthing};
use ymemo_i18n::t;

mod approve;
mod devices;
mod lan;

use crate::state::{Ctx, APP};
use crate::sync::SYNC_FOLDER_ID;
use crate::{ApproveWindow, ListWindow, LockWindow};

/// Where the installers are, which carry `ymemo-sync` with them.
const RELEASES_PAGE: &str = "https://github.com/PfClaKr/Ymemo/releases/latest";

/// How often incoming requests are polled for. Answering one is a person walking to another
/// device, so seconds are fine and a tighter loop would only spend REST calls.
const PENDING_POLL: Duration = Duration::from_secs(2);

/// Consecutive polls a peer must look connected before the waiting panel calls it linked.
///
/// One poll is not enough: while a request is unanswered the peer's TLS handshake completes
/// and is *then* refused, so `connected` flickers true for well under a second on every
/// retry. Two polls two seconds apart never straddle that.
const LINKED_POLLS: u8 = 2;

/// The peer this device asked to be let in by, while the answer has not arrived.
struct Waiting {
    peer_id: String,
    /// Consecutive polls it has looked connected; see [`LINKED_POLLS`].
    connected_polls: u8,
}

/// Smallest window (logical px) that fits the pairing panel without scrolling. Its width is
/// the list's own least: growing wider moved the button that closes the panel out from under
/// the pointer, and a second press opened the settings.
pub(crate) const PAIRING_MIN_SIZE: (f32, f32) = (320.0, 560.0);

/// Grows the window to at least `min` while a panel is open and shrinks it back on close,
/// restoring the size from `saved` so a user-chosen size survives.
///
/// Slint sizes a window once, when it is first shown, and a panel that appears later is
/// simply clipped by whatever height that was — which is how the recovery code ended up cut
/// off halfway through. Every panel taller than the window it opens in goes through here.
pub(crate) fn grow_for_panel(
    win: &slint::Window,
    open: bool,
    min: (f32, f32),
    saved: &Cell<Option<(f32, f32)>>,
) {
    let scale = win.scale_factor();
    let size = win.size();
    let cur = (size.width as f32 / scale, size.height as f32 / scale);
    if open {
        saved.set(Some(cur));
        let want = (cur.0.max(min.0), cur.1.max(min.1));
        if want != cur {
            win.set_size(LogicalSize::new(want.0, want.1));
        }
    } else if let Some((w, h)) = saved.take() {
        win.set_size(LogicalSize::new(w, h));
    }
}

/// Handler for registering a peer's pairing code.
///
/// Registering is only this device's half: it starts dialling a device that has never heard
/// of it, and nothing syncs until that device allows the request. On success the panel is put
/// into the waiting state, showing the verification code the other screen will display, and
/// `waiting` is what the poll below watches to notice the answer.
fn pairing_handler(
    syncthing: Rc<RefCell<Option<Syncthing>>>,
    waiting: Rc<RefCell<Option<Waiting>>>,
    set_state: impl Fn(SharedString, SharedString) + Clone + 'static,
) -> impl Fn(SharedString) + Clone + 'static {
    move |code| {
        let guard = syncthing.borrow();
        let Some(st) = guard.as_ref() else {
            let why = t!("msg.sync_off_cannot_register");
            return set_state(SharedString::from(why), SharedString::new());
        };
        let peer = match PairingCode::decode(&code) {
            Ok(p) => p.syncthing_device_id,
            Err(e) => return set_state(SharedString::from(format!("{e}")), SharedString::new()),
        };
        if let Err(e) = st.share_folder_with(SYNC_FOLDER_ID, &peer) {
            return set_state(
                SharedString::from(t!("msg.register_failed", error = e)),
                SharedString::new(),
            );
        }
        lift_revocation(&peer);
        // The code is only worth showing when our own id is readable; without it there is
        // nothing to derive it from, and the request still works, so this degrades quietly.
        let verify = st
            .device_id()
            .map(|mine| pairing::verification_code(&mine, &peer))
            .unwrap_or_default();
        *waiting.borrow_mut() = Some(Waiting { peer_id: peer, connected_polls: 0 });
        set_state(
            SharedString::from(t!("msg.pair_requested")),
            SharedString::from(verify),
        );
    }
}

/// Takes a device off the vault's removed list, which is what deliberately pairing with it
/// again means. Without this the other devices would go on dropping it, and no amount of
/// re-pairing would take.
fn lift_revocation(peer_id: &str) {
    decide_device(peer_id, true);
}

/// Records in the vault that a device was let in or removed: now, or when it opens. The
/// pairing panel works on the lock screen too, where there is no vault to write to.
fn decide_device(device_id: &str, allowed: bool) {
    DECIDED.with_borrow_mut(|decided| {
        decided.retain(|(id, _)| id != device_id);
        decided.push((device_id.to_string(), allowed));
    });
    APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            settle_decided(&app.ctx);
        }
    });
}

/// Writes down what [`decide_device`] kept, if the vault is open. A removal is applied
/// straight away, so that a re-introduction in the meantime lands on nothing live.
pub(crate) fn settle_decided(ctx: &Ctx) {
    let Some(mut v) = ctx.vault_mut() else { return };
    let written = DECIDED.with_borrow_mut(|decided| {
        decided.retain(|(id, allowed)| match v.decide_device(id, *allowed) {
            Ok(()) => false,
            Err(e) => {
                diag!("could not record a device in the vault: {e}");
                true
            }
        });
        decided.is_empty()
    });
    // What the vault still says of a device it could not be told about is out of date.
    if written {
        crate::sync::apply_revocations(ctx, &v);
    }
}

/// Drops what was decided for a vault that is being wiped.
pub(crate) fn forget_decided() {
    DECIDED.take();
}

/// Registers a paired device id with the shared folder; shared by both LAN paths.
fn register_peer(syncthing: &Rc<RefCell<Option<Syncthing>>>, peer_id: &str) -> String {
    let guard = syncthing.borrow();
    let Some(st) = guard.as_ref() else {
        return t!("msg.sync_off_cannot_register");
    };
    match st.share_folder_with(SYNC_FOLDER_ID, peer_id) {
        Ok(()) => {
            lift_revocation(peer_id);
            t!("msg.lan_connected")
        }
        Err(e) => t!("msg.register_failed", error = e),
    }
}

/// Renders a pairing code as a QR image with a 2-module quiet zone; the UI scales it.
pub(crate) fn qr_image(text: &str) -> Option<slint::Image> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    let quiet = 2usize;
    let size = width + quiet * 2;

    let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(size as u32, size as u32);
    let pixels = buf.make_mut_slice();
    pixels.fill(slint::Rgb8Pixel { r: 255, g: 255, b: 255 });
    for y in 0..width {
        for x in 0..width {
            if colors[y * width + x] == qrcode::Color::Dark {
                pixels[(y + quiet) * size + (x + quiet)] = slint::Rgb8Pixel { r: 0, g: 0, b: 0 };
            }
        }
    }
    Some(slint::Image::from_rgb8(buf))
}

/// Wires up everything about device linking: entering a pairing code, the 6-digit LAN code,
/// watching for vault.json, refreshing and revoking shared devices, and resizing the panel.
///
/// What `wire` needs to know about the vault on disk: where it is, and whether this device
/// made it rather than receiving it over sync. The two travel together because the watcher
/// below is the only thing that reads either.
pub(crate) struct VaultOrigin<'a> {
    pub(crate) dir: &'a std::path::Path,
    pub(crate) created_here: Rc<Cell<bool>>,
}

/// The periodic work is in [`PairingTimers`], each part running only while it has a use.
pub(crate) fn wire(
    lock: &LockWindow,
    list: &ListWindow,
    approve: &ApproveWindow,
    syncthing: &Rc<RefCell<Option<Syncthing>>>,
    vault: VaultOrigin<'_>,
) {
    let VaultOrigin { dir: vault_dir, created_here } = vault;
    // Whose answer we are waiting on, shared by the two panels: registering from either
    // window is the same act, so both show the same waiting state.
    let waiting: Rc<RefCell<Option<Waiting>>> = Rc::new(RefCell::new(None));

    wire_add_peer(lock, list, syncthing, &waiting);
    let pair = lan::wire(lock, list, syncthing);
    let vault_watch = Rc::new(slint::Timer::default());
    watch_for_vault(&vault_watch, lock, vault_dir, created_here);
    let (devices, refresh_devices) = devices::wire(lock, list, syncthing, &waiting);
    let pending = approve::wire(approve, syncthing, &refresh_devices);
    REFRESH_DEVICES.set(Some(refresh_devices));
    lock.on_sync_toggled(|open| panel_toggled(1, open));
    wire_panel_resize(list);

    TIMERS.set(Some(PairingTimers { pair, vault_watch, devices, pending }));
}

/// Pairing by pasting a full device id (both windows, the fallback path).
fn wire_add_peer(
    lock: &LockWindow,
    list: &ListWindow,
    syncthing: &Rc<RefCell<Option<Syncthing>>>,
    waiting: &Rc<RefCell<Option<Waiting>>>,
) {
    let lock_w = lock.as_weak();
    let list_w = list.as_weak();
    let set_state = move |msg: SharedString, code: SharedString| {
        if let Some(w) = lock_w.upgrade() {
            w.set_peer_message(crate::hangul::said(&msg));
            w.set_pair_waiting_code(code.clone());
        }
        if let Some(w) = list_w.upgrade() {
            w.set_peer_message(crate::hangul::said(msg));
            w.set_pair_waiting_code(code);
        }
    };
    let handler = pairing_handler(syncthing.clone(), waiting.clone(), set_state);
    lock.on_add_peer(handler.clone());
    list.on_add_peer(handler);
    lock.on_get_sync(open_releases_page);
    list.on_get_sync(open_releases_page);
}

/// No sync program here: the release page is where the installer that carries it is.
pub(crate) fn open_releases_page() {
    if let Err(e) = crate::update::open_url(RELEASES_PAGE) {
        diag!("could not open the browser: {e}");
    }
}

/// Watch for vault.json: once pairing has synced it to a device that chose "link to an
/// existing device", switch the lock screen to password entry. Without this the user could
/// enter a password first and create a vault with its own salt, diverging keys.
///
/// Stops once there is one; a reset starts it again ([`watch_for_vault_again`]).
fn watch_for_vault(
    watch: &Rc<slint::Timer>,
    lock: &LockWindow,
    vault_dir: &std::path::Path,
    created_here: Rc<Cell<bool>>,
) {
    let timer = Rc::downgrade(watch);
    let lock_weak = lock.as_weak();
    let vault_json = vault_dir.join("vault.json");
    watch.start(TimerMode::Repeated, Duration::from_millis(800), move || {
        let Some(lock) = lock_weak.upgrade() else { return };
        // Said once per arrival, or it would keep wiping "wrong password". A vault this device
        // made is not news: the create path puts the right screen up.
        if lock.get_vault_exists() || created_here.get() {
            timer.upgrade().iter().for_each(|t| t.stop());
            return;
        }
        if !vault_json.exists() {
            return;
        }
        lock.set_vault_exists(true);
        // The header just arrived from the other device, so whether this vault has a recovery
        // code is only knowable now.
        lock.set_has_recovery(ymemo_core::vault::recovery_code_exists(
            vault_json.parent().unwrap_or(&vault_json),
        ));
        lock.set_show_sync(false);
        lock.set_lock_message(Default::default());
        lock.set_lock_news(t!("msg.paired_enter_password").into());
    });
}

/// After a reset: the next vault may come from another device.
pub(crate) fn watch_for_vault_again() {
    TIMERS.with_borrow(|t| t.iter().for_each(|t| t.vault_watch.restart()));
}

/// Resize the window as the pairing panel opens and closes. The panel has to fit on one
/// screen without scrolling, and neither window is that big by default, so it grows while
/// open and shrinks back afterwards.
fn wire_panel_resize(list: &ListWindow) {
    let saved = Rc::new(Cell::new(None));
    let weak = list.as_weak();
    list.on_sync_toggled(move |open| {
        panel_toggled(0, open);
        if let Some(w) = weak.upgrade() {
            grow_for_panel(w.window(), open, PAIRING_MIN_SIZE, &saved);
        }
    });
}

/// A pairing panel opened or closed, the list window's (0) or the lock window's (1). The daemon
/// and the 6-digit code are there only while they have a use.
fn panel_toggled(window: usize, open: bool) {
    PANELS.with_borrow_mut(|panels| panels[window] = open);
    if !open {
        return;
    }
    TIMERS.with_borrow(|t| t.iter().for_each(|t| t.pair.restart()));
    APP.with_borrow(|app| app.iter().for_each(|app| crate::sync::start_for_pairing(&app.ctx)));
}

/// Whether either pairing panel is open.
fn panel_open() -> bool {
    PANELS.with_borrow(|panels| panels.contains(&true))
}

/// Whether someone is pairing: a panel is open, or a device is waiting to be answered.
pub(crate) fn in_use() -> bool {
    panel_open() || ASKING.get()
}

/// The pairing timers. `devices` and `pending` ask the daemon, so they run while it does.
struct PairingTimers {
    pair: Rc<slint::Timer>,
    vault_watch: Rc<slint::Timer>,
    devices: slint::Timer,
    pending: slint::Timer,
}

/// The two windows that carry a pairing panel, so the same update can be written to either.
///
/// They are separate Slint components with separate generated setters, and this is the only
/// place that has to care which one it is holding.
enum Panel {
    Lock(LockWindow),
    List(ListWindow),
}

impl Panel {
    fn set_pair_state(&self, message: SharedString, waiting_code: SharedString) {
        match self {
            Panel::Lock(w) => {
                w.set_peer_message(crate::hangul::said(message));
                w.set_pair_waiting_code(waiting_code);
            }
            Panel::List(w) => {
                w.set_peer_message(crate::hangul::said(message));
                w.set_pair_waiting_code(waiting_code);
            }
        }
    }
}

thread_local! {
    /// Devices let in (`true`) or removed that the vault has not been told of yet.
    static DECIDED: RefCell<Vec<(String, bool)>> = const { RefCell::new(Vec::new()) };
    /// This device's id, once a daemon has said it: one that came up late counts too.
    static MY_ID: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Which pairing panels are open; see [`panel_toggled`].
    static PANELS: RefCell<[bool; 2]> = const { RefCell::new([false; 2]) };
    /// Whether the approval window is showing a request.
    static ASKING: Cell<bool> = const { Cell::new(false) };
    static TIMERS: RefCell<Option<PairingTimers>> = const { RefCell::new(None) };
    /// Reads the shared devices again; see [`refresh_devices`].
    static REFRESH_DEVICES: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Shows the linked devices now instead of on the next poll, for a daemon that just came up.
pub(crate) fn refresh_devices() {
    if let Some(refresh) = REFRESH_DEVICES.with_borrow(Clone::clone) {
        refresh();
    }
}

/// Puts this device's pairing code, and its QR, on the lock and list windows, and keeps the
/// id the 6-digit code needs.
pub(crate) fn show_own_code(st: &Syncthing, lock: &LockWindow, list: &ListWindow) {
    let id = match st.device_id() {
        Ok(id) => id,
        Err(e) => {
            diag!("could not read the device id: {e}");
            return;
        }
    };
    let code = PairingCode::new(&id).encode();
    if let Some(img) = qr_image(&code) {
        lock.set_qr_image(img);
    }
    if let Some(img) = qr_image(&code) {
        list.set_qr_image(img);
    }
    lock.set_my_pairing_code(SharedString::from(code.clone()));
    list.set_my_pairing_code(SharedString::from(code));
    lock.set_sync_available(true);
    list.set_sync_available(true);
    MY_ID.set(Some(id));
    TIMERS.with_borrow(|t| {
        if let Some(t) = t {
            t.devices.restart();
            t.pending.restart();
        }
    });
}

/// The daemon is going: its code leaves the panels, which say so while the next one starts.
pub(crate) fn hide_own_code(lock: &LockWindow, list: &ListWindow) {
    lock.set_my_pairing_code(SharedString::new());
    list.set_my_pairing_code(SharedString::new());
    MY_ID.set(None);
    TIMERS.with_borrow(|t| {
        if let Some(t) = t {
            t.devices.stop();
            t.pending.stop();
        }
    });
}

/// The LAN pairing listener: swaps device ids over a 6-digit code. Only started once our own
/// id is known, since that is what it answers with.
fn start_lan(my_device_id: String) -> Option<lan_pair::PairListener> {
    match lan_pair::PairListener::start(my_device_id) {
        Ok(l) => Some(l),
        Err(e) => {
            diag!("LAN pairing unavailable, continuing without it: {e}");
            None
        }
    }
}
