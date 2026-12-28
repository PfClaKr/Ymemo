//! Ymemo shared core: a pure Rust library used by the Slint desktop app and, through
//! `ymemo-ffi`, by the Flutter mobile app.
//!
//! This file holds the data model ([`Memo`], [`Group`]) and the local SQLite cache
//! ([`Store`]). The layers above live in sibling modules: [`crypto`] (key derivation and
//! AEAD), [`changelog`] (encrypted append-only log), [`vault`] (automerge merge and cache
//! rebuild), [`sync`] (Syncthing control), [`pairing`] and [`lan_pair`] (device linking).
//! [`mod@diag`] is the log file every one of them reports failures to.

pub mod blob;
pub mod changelog;
pub mod crypto;
pub mod diag;
pub mod export;
pub mod fsutil;
mod groups;
pub mod history;
pub mod lan_pair;
pub mod links;
mod model;
pub mod order;
pub mod pairing;
pub mod recovery;
mod store;
pub mod sync;
pub mod title;
pub mod update;
pub mod vault;

pub use groups::{group_children, is_descendant};
pub use model::*;
pub use store::Store;
pub use vault::files::check_size;

/// Hands freed memory back to the system after work that needed far more than it keeps. glibc
/// holds on to it: 160 MB where 30 were in use, after opening a vault of 12,000 memos.
pub fn give_back_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Current time in Unix epoch millis; public so FFI callers share the same clock.
pub fn now_millis() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
