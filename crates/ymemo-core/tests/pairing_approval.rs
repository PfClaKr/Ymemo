//! The approval handshake, against two real Syncthing daemons.
//!
//! `#[ignore]`d, and skipped outright without `YMEMO_SYNCTHING_BIN`: it spawns two daemons,
//! lets them find each other and waits on real timeouts, none of which belongs in the unit
//! suite or on a CI runner that ships no daemon. Run it by hand after touching anything in
//! `sync.rs` or `pairing.rs`:
//!
//! ```text
//! YMEMO_SYNCTHING_BIN=/path/to/syncthing \
//!   cargo test -p ymemo-core --test pairing_approval -- --ignored --nocapture --test-threads=1
//! ```
//!
//! **One at a time.** Between them these tests run five daemons, and in parallel they find
//! each other's announcements and time out on the wrong device.
//!
//! What they pin down are the two claims the whole flow rests on: a device that is dialled by
//! a stranger files the caller as pending rather than silently dropping it and sharing the
//! folder back is all it takes to complete the link, and a vault with three devices in it
//! closes into a mesh instead of leaving the last two unable to reach each other.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ymemo_core::pairing;
use ymemo_core::sync::{Syncthing, VAULT_FOLDER_ID};

/// How long to wait for one side to notice the other: discovery, a dial attempt, and — for
/// the mesh — a reconnect for the introduction to ride on.
///
/// Generous on purpose. Nothing waits the whole time when things are working, and run one
/// after another these tests put half a dozen daemons through one machine's discovery, where
/// a minute is not always enough.
const REACH_TIMEOUT: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(500);

struct Device {
    st: Syncthing,
    id: String,
    home: PathBuf,
    vault: PathBuf,
}

impl Drop for Device {
    fn drop(&mut self) {
        // The daemon goes down with `st`; its home and the vault are ours to clean up.
        let _ = std::fs::remove_dir_all(&self.home);
        let _ = std::fs::remove_dir_all(&self.vault);
    }
}

fn temp_dir(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ymemo-{what}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn start(binary: &Path, label: &str) -> Device {
    let home = temp_dir("sthome");
    let vault = temp_dir("vault");
    let st = Syncthing::spawn(binary, &home).expect("spawn syncthing");
    let id = st.device_id().expect("device id");
    st.ensure_folder(VAULT_FOLDER_ID, "Ymemo Vault", &vault).expect("register the folder");
    println!("{label}: {id}");
    Device { st, id, home, vault }
}

/// Polls `f` until it returns true, or panics with `what` after [`REACH_TIMEOUT`].
fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + REACH_TIMEOUT;
    while Instant::now() < deadline {
        if f() {
            return;
        }
        std::thread::sleep(POLL);
    }
    panic!("timed out waiting for {what}");
}

#[test]
#[ignore = "spawns two syncthing daemons; needs YMEMO_SYNCTHING_BIN"]
fn a_scanned_device_shows_up_as_pending_and_approving_it_links_both_sides() {
    let Some(binary) = std::env::var_os("YMEMO_SYNCTHING_BIN").map(PathBuf::from) else {
        eprintln!("YMEMO_SYNCTHING_BIN not set; skipping");
        return;
    };

    // A is the device holding the vault and showing its pairing code.
    let a = start(&binary, "A (shows the code)");
    let b = start(&binary, "B (scans it)");

    // Something for B to receive, so "linked" can be checked by the data arriving rather
    // than by a status flag alone.
    std::fs::write(a.vault.join("vault.json"), br#"{"pretend":"header"}"#).unwrap();

    // Both sides derive the same verification code from the two ids, with no exchange.
    assert_eq!(
        pairing::verification_code(&a.id, &b.id),
        pairing::verification_code(&b.id, &a.id),
    );

    // --- B scans A's code. This is B's half and nothing more. ---
    b.st.share_folder_with(VAULT_FOLDER_ID, &a.id).unwrap();
    // There used to be an assertion here that A's pending list was still empty, standing for
    // "A can only have heard of B by being dialled". It was a race the test cannot win — on
    // one machine B's dial lands before the next REST call returns — and it started failing
    // once peers became introducers, which is a timing change and not a behavioural one.
    // The claim it was making is the `wait_for` below: A learns of B with nothing scanned
    // back, and the only way that can happen is an inbound connection.

    // --- A learns of the request without anyone scanning anything back. ---
    wait_for("B to appear as a pending device on A", || {
        a.st.pending_devices().unwrap().iter().any(|d| d.id == b.id)
    });

    // --- Refusing clears the entry; it is Syncthing's list, not a permanent block. ---
    a.st.dismiss_pending_device(&b.id).unwrap();
    assert!(!a.st.pending_devices().unwrap().iter().any(|d| d.id == b.id));

    // --- Allowing is just sharing the folder back. ---
    wait_for("B to ask again after being dismissed", || {
        a.st.pending_devices().unwrap().iter().any(|d| d.id == b.id)
    });
    a.st.share_folder_with(VAULT_FOLDER_ID, &b.id).unwrap();

    wait_for("the vault to reach B", || b.vault.join("vault.json").is_file());
    wait_for("Syncthing to drop the answered request", || {
        a.st.pending_devices().unwrap().is_empty()
    });

    assert!(
        a.st.shared_devices(VAULT_FOLDER_ID).unwrap().iter().any(|d| d.id == b.id),
        "A should list B once the link is up"
    );
}

/// Every device that shares the vault ends up knowing every other one, even the ones it was
/// never paired with by hand.
///
/// The shape this is about: a user pairs their laptop with their phone, and later pairs the
/// laptop with a tablet. Nobody pairs the phone with the tablet, and without introduction
/// nobody ever does — the two hold the same vault and cannot reach each other, so a memo
/// written on the phone waits for the laptop to be switched on before the tablet sees it.
///
/// Syncthing's answer is the introducer flag, which `share_folder_with` sets on every peer:
/// a device passes on the peers it shares the folder with, so the mesh closes itself.
#[test]
#[ignore = "spawns three syncthing daemons; needs YMEMO_SYNCTHING_BIN"]
fn a_new_device_reaches_the_others_without_being_paired_with_each() {
    let Some(binary) = std::env::var_os("YMEMO_SYNCTHING_BIN").map(PathBuf::from) else {
        eprintln!("YMEMO_SYNCTHING_BIN not set; skipping");
        return;
    };

    let a = start(&binary, "A (the first device)");
    let b = start(&binary, "B (paired with A)");
    let c = start(&binary, "C (paired with A, later)");

    // Both pairings go through A, which is what the app's two flows produce: one device
    // shows a code and the other scans it, and only those two exchange anything.
    for peer in [&b, &c] {
        a.st.share_folder_with(VAULT_FOLDER_ID, &peer.id).unwrap();
        peer.st.share_folder_with(VAULT_FOLDER_ID, &a.id).unwrap();
    }

    let knows = |d: &Device, id: &str| {
        d.st.shared_devices(VAULT_FOLDER_ID).unwrap().iter().any(|s| s.id == id)
    };

    // Wait until the pairings themselves are live, so a failure below is about introduction
    // and not about two daemons that never found each other.
    wait_for("B and C to connect to A", || {
        let up = |d: &Device| {
            d.st.shared_devices(VAULT_FOLDER_ID).unwrap().iter().any(|s| s.id == a.id && s.connected)
        };
        up(&b) && up(&c)
    });

    wait_for("B to learn about C through A", || knows(&b, &c.id));
    wait_for("C to learn about B through A", || knows(&c, &b.id));

    // And the point of knowing: they talk to each other rather than through A.
    wait_for("B and C to connect directly", || {
        let direct = |d: &Device, id: &str| {
            d.st.shared_devices(VAULT_FOLDER_ID).unwrap().iter().any(|s| s.id == id && s.connected)
        };
        direct(&b, &c.id) && direct(&c, &b.id)
    });
}




/// A device removed from the vault stays removed, even though every peer is an introducer.
///
/// This is the other half of the mesh. Introduction is what makes three devices reach each
/// other, and it is also what used to undo a removal: the peers that still had the device
/// handed it straight back, so it flapped for a minute and returned. What settles it is every
/// device applying the same list, which is why the list travels in the vault — see
/// `RevokedDevice`. Here the vault is stood in for by the list itself, since what is being
/// tested is the daemon half: once each remaining device has applied it, nobody offers the
/// removed device and there is nothing left to introduce.
#[test]
#[ignore = "spawns three syncthing daemons; needs YMEMO_SYNCTHING_BIN"]
fn a_removed_device_is_not_introduced_back() {
    let Some(binary) = std::env::var_os("YMEMO_SYNCTHING_BIN").map(PathBuf::from) else {
        eprintln!("YMEMO_SYNCTHING_BIN not set; skipping");
        return;
    };

    let a = start(&binary, "A");
    let b = start(&binary, "B");
    let c = start(&binary, "C (the one to remove)");
    for peer in [&b, &c] {
        a.st.share_folder_with(VAULT_FOLDER_ID, &peer.id).unwrap();
        peer.st.share_folder_with(VAULT_FOLDER_ID, &a.id).unwrap();
    }
    let knows = |d: &Device, id: &str| {
        d.st.shared_devices(VAULT_FOLDER_ID).unwrap().iter().any(|s| s.id == id)
    };
    wait_for("the mesh to close", || knows(&b, &c.id) && knows(&c, &b.id));

    // The removal, as the app makes it: the device that was asked drops the peer, and every
    // other device applies the same list on its next merge.
    let revoked = [c.id.clone()];
    a.st.unshare_folder_with(VAULT_FOLDER_ID, &c.id).unwrap();

    // Settle first. B has not applied the list yet, so for a moment it is still offering C
    // and A can be introduced to it again — the merge timer is what closes that window, and
    // it is a poll, not an instant.
    let apply = || {
        for device in [&a, &b] {
            device.st.apply_revocations(VAULT_FOLDER_ID, &revoked).unwrap();
        }
    };
    // Waited for rather than slept through: how long it takes depends on when each daemon
    // next reconnects, and a fixed pause is a flake on a busy machine.
    let mut clean = 0;
    let settle = Instant::now() + REACH_TIMEOUT;
    while clean < 5 {
        assert!(Instant::now() < settle, "the removal never settled");
        apply();
        clean = if !knows(&a, &c.id) && !knows(&b, &c.id) { clean + 1 } else { 0 };
        std::thread::sleep(Duration::from_secs(2));
    }

    // Then it has to *stay* gone, through the reconnect interval that used to bring it back:
    // without this it returned inside a minute, and flapped on the way.
    let hold = Instant::now() + Duration::from_secs(90);
    while Instant::now() < hold {
        apply();
        assert!(!knows(&a, &c.id), "A took C back");
        assert!(!knows(&b, &c.id), "B took C back");
        std::thread::sleep(Duration::from_secs(3));
    }

    // And the two that remain are still a working pair, so a removal is not a fallen mesh.
    assert!(knows(&a, &b.id) && knows(&b, &a.id), "A and B should still share the vault");
}

/// Let in again on one device, a removed one has to come back on the others too: they had
/// parked it, and an introduction does not wake a parked device.
#[test]
#[ignore = "spawns three syncthing daemons; needs YMEMO_SYNCTHING_BIN"]
fn a_device_let_in_again_reaches_the_others() {
    let Some(binary) = std::env::var_os("YMEMO_SYNCTHING_BIN").map(PathBuf::from) else {
        eprintln!("YMEMO_SYNCTHING_BIN not set; skipping");
        return;
    };
    let a = start(&binary, "A");
    let b = start(&binary, "B");
    let c = start(&binary, "C (removed, then let in again)");
    for peer in [&b, &c] {
        a.st.share_folder_with(VAULT_FOLDER_ID, &peer.id).unwrap();
        peer.st.share_folder_with(VAULT_FOLDER_ID, &a.id).unwrap();
    }
    let knows = |d: &Device, id: &str| {
        d.st.shared_devices(VAULT_FOLDER_ID).unwrap().iter().any(|s| s.id == id)
    };
    wait_for("the mesh to close", || knows(&b, &c.id) && knows(&c, &b.id));

    let removed = [c.id.clone()];
    a.st.unshare_folder_with(VAULT_FOLDER_ID, &c.id).unwrap();
    // At every merge, as the app does: an introduction under way can undo a single one.
    wait_for("C to be gone", || {
        for device in [&a, &b] {
            device.st.apply_revocations(VAULT_FOLDER_ID, &removed).unwrap();
        }
        !knows(&a, &c.id) && !knows(&b, &c.id)
    });

    // Paired with A again; B merges the vault, which no longer says it was removed.
    a.st.share_folder_with(VAULT_FOLDER_ID, &c.id).unwrap();
    wait_for("C to be back on B", || {
        b.st.apply_revocations(VAULT_FOLDER_ID, &[]).unwrap();
        b.st.shared_devices(VAULT_FOLDER_ID).unwrap().iter().any(|s| s.id == c.id && s.connected)
    });
}

/// A vault started over has removed nobody, so a device parked for the old one may ask again.
#[test]
#[ignore = "spawns two syncthing daemons; needs YMEMO_SYNCTHING_BIN"]
fn a_device_removed_before_a_reset_can_ask_again() {
    let Some(binary) = std::env::var_os("YMEMO_SYNCTHING_BIN").map(PathBuf::from) else {
        eprintln!("YMEMO_SYNCTHING_BIN not set; skipping");
        return;
    };
    let a = start(&binary, "A");
    let b = start(&binary, "B");
    a.st.apply_revocations(VAULT_FOLDER_ID, std::slice::from_ref(&b.id)).unwrap();
    a.st.remove_folder(VAULT_FOLDER_ID).unwrap();
    a.st.ensure_folder(VAULT_FOLDER_ID, "Ymemo Vault", &a.vault).unwrap();

    b.st.share_folder_with(VAULT_FOLDER_ID, &a.id).unwrap();
    wait_for("B to be asking", || a.st.pending_devices().unwrap().iter().any(|d| d.id == b.id));
}

/// A device that was removed can be connected again, and the vault reaches it.
///
/// The scenario a user actually hits: two devices, one is removed by mistake or on purpose,
/// and later it is paired again. Both halves have to work — the removal has to stop the sync,
/// and pairing again has to start it, with nothing left over from the removal getting in the
/// way. It nearly does not: a removed peer is parked **paused** rather than deleted (see
/// `Syncthing::apply_revocations`), so re-pairing has to wake it rather than assume a fresh
/// device.
#[test]
#[ignore = "spawns two syncthing daemons; needs YMEMO_SYNCTHING_BIN"]
fn a_removed_device_can_be_connected_again() {
    let Some(binary) = std::env::var_os("YMEMO_SYNCTHING_BIN").map(PathBuf::from) else {
        eprintln!("YMEMO_SYNCTHING_BIN not set; skipping");
        return;
    };
    let a = start(&binary, "A");
    let b = start(&binary, "B");

    a.st.share_folder_with(VAULT_FOLDER_ID, &b.id).unwrap();
    b.st.share_folder_with(VAULT_FOLDER_ID, &a.id).unwrap();

    let connected = |d: &Device, id: &str| {
        d.st.shared_devices(VAULT_FOLDER_ID).unwrap().iter().any(|s| s.id == id && s.connected)
    };
    let listed = |d: &Device, id: &str| {
        d.st.shared_devices(VAULT_FOLDER_ID).unwrap().iter().any(|s| s.id == id)
    };
    wait_for("A and B to connect", || connected(&a, &b.id) && connected(&b, &a.id));

    // Syncthing learns a peer's name over the connection; the list shows it rather than a
    // wall of device ids, and an empty name would make every row look the same.
    let named = a.st.shared_devices(VAULT_FOLDER_ID).unwrap();
    let b_row = named.iter().find(|d| d.id == b.id).expect("B should be listed on A");
    assert!(!b_row.name.is_empty(), "A should have learned B's name, got {:?}", b_row.name);

    // --- Removed, the way the app does it: dropped, then the list applied. ---
    a.st.unshare_folder_with(VAULT_FOLDER_ID, &b.id).unwrap();
    let revoked = [b.id.clone()];
    a.st.apply_revocations(VAULT_FOLDER_ID, &revoked).unwrap();
    assert!(!listed(&a, &b.id), "B should be gone from A's list");
    wait_for("the two to stop talking", || !connected(&a, &b.id));

    // --- Connected again. The parked entry has to come back to life. ---
    a.st.share_folder_with(VAULT_FOLDER_ID, &b.id).unwrap();
    wait_for("A and B to connect again", || connected(&a, &b.id) && connected(&b, &a.id));
    assert!(listed(&a, &b.id), "B should be back in A's list");
}

#[test]
#[ignore = "spawns a syncthing daemon; needs YMEMO_SYNCTHING_BIN"]
fn a_device_is_not_linked_to_itself() {
    let Some(binary) = std::env::var_os("YMEMO_SYNCTHING_BIN").map(PathBuf::from) else {
        eprintln!("YMEMO_SYNCTHING_BIN not set; skipping");
        return;
    };
    let only = start(&binary, "only");
    assert!(only.st.share_folder_with(VAULT_FOLDER_ID, &only.st.device_id().unwrap()).is_err());
}

/// A vault reset while the daemon was down: the next one still had the old folder, stopped by
/// its missing marker, so nothing linked afterwards ever synced.
#[test]
#[ignore = "spawns two syncthing daemons; needs YMEMO_SYNCTHING_BIN"]
fn a_vault_reset_while_the_daemon_is_down_can_be_linked_again() {
    let Some(binary) = std::env::var_os("YMEMO_SYNCTHING_BIN").map(PathBuf::from) else {
        eprintln!("YMEMO_SYNCTHING_BIN not set; skipping");
        return;
    };
    let b = start(&binary, "B");
    let (home, vault) = (temp_dir("sthome"), temp_dir("vault"));
    let up = || {
        let st = Syncthing::spawn(&binary, &home).unwrap();
        st.ensure_folder(VAULT_FOLDER_ID, "Ymemo Vault", &vault).unwrap();
        st
    };
    let link = |a: &Syncthing| {
        a.share_folder_with(VAULT_FOLDER_ID, &b.id).unwrap();
        b.st.share_folder_with(VAULT_FOLDER_ID, &a.device_id().unwrap()).unwrap();
    };
    std::fs::write(b.vault.join("vault.json"), "header").unwrap();
    let a = up();
    link(&a);
    wait_for("the vault to reach A", || vault.join("vault.json").is_file());

    a.shutdown().unwrap();
    ymemo_core::vault::wipe(&vault).unwrap();
    let a = up();
    assert!(a.shared_devices(VAULT_FOLDER_ID).unwrap().is_empty(), "A should be unlinked");

    link(&a);
    wait_for("the vault to reach A again", || vault.join("vault.json").is_file());
    assert!(b.vault.join("vault.json").is_file(), "the reset must not reach B");
    drop(a);
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&vault);
}

/// The app's data moved to another place, daemon and all: the folder stayed registered at the
/// old one, and nothing synced any more.
#[test]
#[ignore = "spawns two syncthing daemons; needs YMEMO_SYNCTHING_BIN"]
fn a_vault_that_was_moved_goes_on_syncing() {
    let Some(binary) = std::env::var_os("YMEMO_SYNCTHING_BIN").map(PathBuf::from) else {
        eprintln!("YMEMO_SYNCTHING_BIN not set; skipping");
        return;
    };
    let b = start(&binary, "B");
    let (home, old, new) = (temp_dir("sthome"), temp_dir("vault"), temp_dir("vault"));
    let up = |vault: &Path| {
        let st = Syncthing::spawn(&binary, &home).unwrap();
        st.ensure_folder(VAULT_FOLDER_ID, "Ymemo Vault", vault).unwrap();
        st
    };
    let a = up(&old);
    a.share_folder_with(VAULT_FOLDER_ID, &b.id).unwrap();
    b.st.share_folder_with(VAULT_FOLDER_ID, &a.device_id().unwrap()).unwrap();
    std::fs::write(b.vault.join("vault.json"), "header").unwrap();
    wait_for("the vault to reach A", || old.join("vault.json").is_file());

    a.shutdown().unwrap();
    std::fs::remove_dir(&new).unwrap();
    std::fs::rename(&old, &new).unwrap();
    let a = up(&new);
    std::fs::write(b.vault.join("later"), "x").unwrap();
    wait_for("what B wrote next to reach A", || new.join("later").is_file());
    std::fs::write(new.join("back"), "x").unwrap();
    wait_for("what A wrote to reach B", || b.vault.join("back").is_file());
    assert_eq!(a.shared_devices(VAULT_FOLDER_ID).unwrap().len(), 1);
    drop(a);
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&new);
}
