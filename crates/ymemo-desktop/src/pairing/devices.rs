//! The devices this vault is shared with: the list both windows show, and removing one.

use slint::{ComponentHandle, Model, ModelRc, SharedString, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use ymemo_core::diag;
use ymemo_core::sync::Syncthing;
use ymemo_i18n::t;

use crate::sync::{to_shared_row, SYNC_FOLDER_ID};
use crate::{ListWindow, LockWindow, SharedDeviceRow};

use super::{Panel, Waiting, LINKED_POLLS};

/// Keeps the shared-device list fresh and wires the remove button. Returns the timer that
/// refreshes it and the refresh itself, which the approval flow calls straight after letting
/// a device in.
pub(super) fn wire(
    lock: &LockWindow,
    list: &ListWindow,
    syncthing: &Rc<RefCell<Option<Syncthing>>>,
    waiting: &Rc<RefCell<Option<Waiting>>>,
) -> (slint::Timer, Rc<dyn Fn()>) {
    let devices_timer = slint::Timer::default();
    // Both windows share one model, so updating it updates both.
    let devices_model: Rc<VecModel<SharedDeviceRow>> = Rc::new(VecModel::from(Vec::new()));
    lock.set_shared_devices(ModelRc::from(devices_model.clone()));
    list.set_shared_devices(ModelRc::from(devices_model.clone()));

    let refresh_devices = {
        let syncthing = syncthing.clone();
        let devices_model = devices_model.clone();
        let waiting = waiting.clone();
        let lock_w = lock.as_weak();
        let list_w = list.as_weak();
        move || {
            let guard = syncthing.borrow();
            let Some(st) = guard.as_ref() else { return };
            let devices = match st.shared_devices(SYNC_FOLDER_ID) {
                Ok(list) => list,
                Err(e) => return diag!("could not list the shared devices: {e}"),
            };

            // Has the device we asked let us in yet? It has to look connected on
            // LINKED_POLLS polls running, because a refused request flickers connected on
            // every retry (see the constant).
            let mut linked = false;
            if let Some(w) = waiting.borrow_mut().as_mut() {
                let up = devices.iter().any(|d| d.id == w.peer_id && d.connected);
                w.connected_polls = if up { w.connected_polls + 1 } else { 0 };
                linked = w.connected_polls >= LINKED_POLLS;
            }
            if linked {
                *waiting.borrow_mut() = None;
                let msg = SharedString::from(t!("msg.pair_connected"));
                for w in [lock_w.upgrade().map(Panel::Lock), list_w.upgrade().map(Panel::List)]
                    .into_iter()
                    .flatten()
                {
                    w.set_pair_state(msg.clone(), SharedString::new());
                }
            }

            let online = devices.iter().filter(|d| d.connected).count() as i32;
            if let Some(w) = list_w.upgrade() {
                w.set_linked_devices(devices.len() as i32);
                w.set_online_devices(online);
            }
            // Only when it changed: new rows under a click in progress lose it.
            let rows: Vec<_> = devices.into_iter().map(to_shared_row).collect();
            if devices_model.iter().ne(rows.iter().cloned()) {
                devices_model.set_vec(rows);
            }
        }
    };

    {
        let refresh = refresh_devices.clone();
        let waiting = waiting.clone();
        let list_w = list.as_weak();
        devices_timer.start(TimerMode::Repeated, Duration::from_secs(4), move || {
            // Nobody sees it otherwise, and each time asks the daemon three things.
            let seen = || list_w.upgrade().is_some_and(|w| crate::window::on_screen(w.window()));
            if waiting.borrow().is_some() || super::panel_open() || seen() {
                refresh();
            }
        });
        devices_timer.stop(); // until a daemon is up
    }

    {
        let syncthing = syncthing.clone();
        let refresh = refresh_devices.clone();
        let lock_w = lock.as_weak();
        let list_w = list.as_weak();
        let waiting = waiting.clone();
        let unshare = move |id: SharedString| {
            let msg = match syncthing.borrow().as_ref() {
                Some(st) => match st.unshare_folder_with(SYNC_FOLDER_ID, id.as_str()) {
                    Ok(()) => {
                        // Nobody is left to wait for: its code stayed up for good.
                        if waiting.borrow_mut().take_if(|w| w.peer_id == id.as_str()).is_some() {
                            let panels = [lock_w.upgrade().map(Panel::Lock), list_w.upgrade().map(Panel::List)];
                            for w in panels.into_iter().flatten() {
                                w.set_pair_state(SharedString::new(), SharedString::new());
                            }
                        }
                        t!("msg.unshared")
                    }
                    Err(e) => t!("msg.unshare_failed", error = e),
                },
                None => t!("msg.sync_off"),
            };
            // Dropping the peer here alone does not hold: the devices that still have it
            // introduce it again. The vault tells them, and parks its entry here, which has to
            // come after the drop: that one deletes the entry.
            super::decide_device(id.as_str(), false);
            let msg = crate::hangul::said(msg);
            if let Some(w) = lock_w.upgrade() {
                w.set_lan_message(msg.clone());
            }
            if let Some(w) = list_w.upgrade() {
                w.set_lan_message(msg);
            }
            refresh(); // update the list right away
        };
        lock.on_unshare(unshare.clone());
        list.on_unshare(unshare);
    }
    (devices_timer, Rc::new(refresh_devices))
}
