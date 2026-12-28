//! Reads only what the logs gained: since the last merge, or since the document was put aside
//! in the cache. At the first sign that a log is not simply longer, everything is replayed:
//! 1.8 s instead of 60 ms on a vault with 20,000 edits. Measured.

use std::collections::{BTreeMap, HashSet};

use anyhow::{bail, Result};
use automerge::{ActorId, AutoCommit, Change};

use super::doc::merge_changes;
use super::{LogState, Vault, LOGS_DIR};
use crate::changelog::{ChangeLog, ReadTo};

/// How far each log has been read, by file name. Only kept while every record in every one of
/// them opened, parsed and went into the document.
pub(super) type Position = BTreeMap<String, ReadTo>;

/// How many records opening the vault may replay before it puts the document aside again.
/// About 40 ms of replaying, against 60 ms of writing.
const SNAPSHOT_AFTER: usize = 500;

impl Vault {
    /// Adds what the logs gained since `self.position`. `false` when that is not enough and
    /// they have to be read from the start; the document may then hold part of the new changes.
    pub(super) fn catch_up(&mut self, state: &LogState) -> Result<bool> {
        let Some(position) = &self.position else { return Ok(false) };
        let Some((changes, next)) = self.read_from(position, state)? else { return Ok(false) };

        let actor = ActorId::from(self.device_id.as_bytes());
        let before = self.last_own_seq();
        let own: HashSet<_> = changes
            .iter()
            .filter(|c| *c.actor_id() == actor && c.seq() > before)
            .map(Change::hash)
            .collect();
        let read = changes.len();
        // Refuses two changes with one number, which is what `without_forks` is there for.
        if let Err(e) = merge_changes(&mut self.doc, changes) {
            crate::diag!("the new changes do not follow on, reading the logs again: {e}");
            return Ok(false);
        }
        if self.last_own_seq() != before + own.len() as u64 {
            return Ok(false);
        }
        self.position = Some(next);
        self.replayed += read;
        Ok(true)
    }

    /// The changes after `position` in every log, and where they end. `None` unless each log
    /// `position` knows is still there, begins the same and reads cleanly to its end.
    pub(super) fn read_from(
        &self,
        position: &Position,
        state: &LogState,
    ) -> Result<Option<(Vec<Change>, Position)>> {
        let mut changes = Vec::new();
        let mut next = Position::new();
        for (name, _, _) in state {
            let Some(name) = name.to_str() else { return Ok(None) };
            let start = position.get(name).cloned().unwrap_or_default();
            let log = ChangeLog::open(self.dir.join(LOGS_DIR).join(name), self.key.clone());
            let Some((records, end)) = log.read_from(&start)? else { return Ok(None) };
            for record in records {
                let Ok(change) = Change::from_bytes(record) else { return Ok(None) };
                changes.push(change);
            }
            next.insert(name.to_string(), end);
        }
        Ok(position.keys().all(|name| next.contains_key(name)).then_some((changes, next)))
    }

    /// The number of the last change in the document that this device made.
    pub(super) fn last_own_seq(&mut self) -> u64 {
        self.doc.get_last_local_change().map_or(0, |c| c.seq())
    }

    /// Starts from the document put aside in the cache, if there is one that still opens.
    pub(super) fn load_snapshot(&mut self) {
        match self.read_snapshot() {
            Ok(Some((doc, position))) => {
                self.doc = doc;
                self.doc.set_actor(ActorId::from(self.device_id.as_bytes()));
                self.position = Some(position);
            }
            Ok(None) => {}
            Err(e) => crate::diag!("starting from the logs, the snapshot does not open: {e}"),
        }
    }

    fn read_snapshot(&self) -> Result<Option<(AutoCommit, Position)>> {
        let Some(sealed) = self.store.snapshot()? else { return Ok(None) };
        let plain = self.key.decrypt(&sealed)?;
        let Some((len, rest)) = plain.split_first_chunk::<4>() else { bail!("too short") };
        let len = u32::from_le_bytes(*len) as usize;
        let Some((position, doc)) = rest.split_at_checked(len) else { bail!("cut off") };
        Ok(Some((AutoCommit::load(doc)?, serde_json::from_slice(position)?)))
    }

    /// Puts the document aside once enough has been replayed to be worth it. Encrypted: unlike
    /// the rest of the cache it holds everything that was ever deleted.
    pub(super) fn save_snapshot_if_due(&mut self) {
        if self.replayed < SNAPSHOT_AFTER || !self.unwritten.is_empty() {
            return;
        }
        // A change still waiting for another device's log is not in what `save` writes.
        if !self.doc.get_missing_deps(&[]).is_empty() {
            return;
        }
        let Some(position) = &self.position else { return };
        match serde_json::to_vec(position) {
            Ok(position) => {
                let mut plain = (position.len() as u32).to_le_bytes().to_vec();
                plain.extend(position);
                plain.extend(self.doc.save_nocompress());
                let saved = self.key.encrypt(&plain).and_then(|s| self.store.put_snapshot(&s));
                match saved {
                    Ok(()) => self.replayed = 0,
                    Err(e) => crate::diag!("could not put the document aside: {e}"),
                }
            }
            Err(e) => crate::diag!("could not put the document aside: {e}"),
        }
    }
}
