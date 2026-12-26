//! Where a memo or a folder has been: every past version, read out of the change logs.
//!
//! ## Why not Syncthing's file versioning
//!
//! Syncthing can keep copies of files it replaces, and it is tempting to call those the
//! history. They are not. A `.ymlog` is **append-only**, so the copy Syncthing would keep is
//! a prefix of the file it already has — the same edits, stored twice, with no record of
//! which memo they belong to. Worse, the versions live outside the encryption's reach as far
//! as meaning goes: to read one you would have to decrypt it and replay it anyway, which is
//! exactly what this module does against the live log, only without the duplicate on disk.
//!
//! The history is already in the vault. Every edit is an automerge change carrying the
//! device that made it and when, no device ever rewrites another's log, and nothing is
//! deleted — [`crate::vault`]. This module reads that.
//!
//! Syncthing's versioning is still worth having, for a different job: an own log truncated
//! by a full disk or a crash syncs that truncation everywhere, and a kept copy is the only
//! way back. [`crate::sync::Syncthing::set_folder_versioning`] turns it on for that reason, and
//! calls it what it is — a backup, not a history.
//!
//! ## How it is read
//!
//! The way `git log -- one/file` reads: walk the changes in order, ask each one **whether it
//! touched this memo**, and read the memo only at the ones that did, with `get_at`.
//!
//! Every operation names the object it works on, so the decoded change alone answers that
//! (`Trail`). Asking the document, one `diff_obj` per change, took 12.9 s on a vault with
//! 20,000 changes; this takes 0.8 s. Measured.
//!
//! The point read at is the **causal frontier** after each change, not the change's own hash:
//! two devices editing at once produce changes neither has seen, and reading one alone shows
//! that branch without the other's edit. The newest revision would then be missing an edit
//! that `restore` writes back field by field — putting the latest version back would undo it.

use std::collections::BTreeMap;

use anyhow::Result;
use automerge::legacy::{Key, ObjectId, OpId, OpType};
use automerge::{AutoCommit, Change, ChangeHash, ObjId, ObjType, ReadDoc, ScalarValue, Value};

/// Which map in the document a history is being read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entity {
    Memo,
    Group,
}

impl Entity {
    /// The `ROOT` key holding this kind.
    pub(crate) fn root_key(self) -> &'static str {
        match self {
            Entity::Memo => "memos",
            Entity::Group => "groups",
        }
    }

    /// The fields a revision records, in display order. Anything not listed here — a photo's
    /// display width, say — is left to its own record.
    pub(crate) fn fields(self) -> &'static [&'static str] {
        match self {
            Entity::Memo => &["title", "body", "color", "opacity", "group_id", "created_at"],
            Entity::Group => &["name", "parent_id", "color", "created_at"],
        }
    }
}

/// What a revision did to the entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionKind {
    /// The first revision: the memo or folder appeared.
    Created,
    /// A later revision that changed at least one field.
    Edited,
    /// It was removed. Its earlier revisions stay readable, and it can be restored.
    Deleted,
}

/// One point in an entity's past.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    /// When the change was made, in unix epoch **millis**. Automerge records seconds, so
    /// this is that value scaled up; two edits in the same second share a timestamp.
    pub at: i64,
    /// The device that made it — the actor id, which the vault sets to the device id.
    /// Empty when the actor is not a device id (a document written by another tool).
    pub device: String,
    pub kind: RevisionKind,
    /// Every field's value **as of this revision**, not just the ones that moved.
    /// Missing fields are absent rather than empty. Empty for a [`RevisionKind::Deleted`].
    pub fields: BTreeMap<String, String>,
    /// The fields this revision actually changed, in the order the entity lists them.
    pub changed: Vec<String>,
}

impl Revision {
    /// A field's value at this revision, or `""` when it carried none.
    pub fn field(&self, name: &str) -> &str {
        self.fields.get(name).map(String::as_str).unwrap_or("")
    }
}

/// The first line that `after` has and `before` did not, for a list of versions to quote. When
/// lines were only taken out, the first of those, behind a minus.
pub fn changed_line(before: &str, after: &str) -> Option<String> {
    const MAX: usize = 60;
    let (old, new): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let same_start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[same_start..], &new[same_start..]);
    let same_end = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a == b).count();
    let first = |lines: &[&str]| {
        let mut changed = lines[..lines.len() - same_end].iter().map(|l| l.trim());
        let line = changed.find(|l| !l.is_empty() && crate::title::fence_tag(l).is_none())?;
        let cut: String = line.chars().take(MAX).collect();
        Some(if cut.len() < line.len() { cut + "…" } else { cut })
    };
    first(new).or_else(|| Some(format!("− {}", first(old)?)))
}

/// The revisions of one entity, oldest first.
///
/// Walks the document's changes in causal order and stops only at the ones that touched
/// `id` — see the note at the top of this file for why that is the whole trick.
pub(crate) fn revisions(doc: &mut AutoCommit, entity: Entity, id: &str) -> Result<Vec<Revision>> {
    // The maps the entity can live in. More than one when two devices made it at once.
    let maps = crate::vault::root_maps(doc, entity.root_key())?;
    let mut trail = Trail::new(&maps, id);
    let mut previous: Option<BTreeMap<String, String>> = None;
    let mut out: Vec<Revision> = Vec::new();
    let mut after: Vec<ChangeHash> = Vec::new();

    for change in doc.get_changes(&[]) {
        // The frontier after this change: everything seen so far, with the changes it
        // supersedes dropped. **Not** the change's own hash on its own — that reads the
        // state on one branch, and on two devices editing at once the newest revision then
        // shows one device's work without the other's. Restoring it would quietly undo the
        // other edit, which is the one thing a history must never do.
        after.retain(|h| !change.deps().contains(h));
        after.push(change.hash());
        if !trail.touched_by(&change) {
            continue; // about some other memo, which is nearly all of them
        }
        let here = maps.iter().find_map(|map| match doc.get_at(map, id, &after) {
            Ok(Some((Value::Object(ObjType::Map), o))) => Some(o),
            _ => None,
        });

        let current = here.map(|o| snapshot_at(doc, entity, &o, &after));
        let kind = match (&previous, &current) {
            (None, Some(_)) => RevisionKind::Created,
            (Some(before), Some(after)) if before != after => RevisionKind::Edited,
            (Some(_), None) => RevisionKind::Deleted,
            // Touched without changing anything this records — a field outside `fields()`.
            _ => continue,
        };

        let changed = match (&previous, &current) {
            (Some(before), Some(after)) => entity
                .fields()
                .iter()
                .filter(|f| before.get(**f) != after.get(**f))
                .map(|f| (*f).to_string())
                .collect(),
            // A creation "changes" whatever it arrived with; a deletion changes nothing.
            (None, Some(after)) => entity
                .fields()
                .iter()
                .filter(|f| after.contains_key(**f))
                .map(|f| (*f).to_string())
                .collect(),
            _ => Vec::new(),
        };

        out.push(Revision {
            // Automerge timestamps are seconds; the rest of the model speaks millis.
            at: change.timestamp().saturating_mul(1000),
            device: String::from_utf8(change.actor_id().to_bytes().to_vec()).unwrap_or_default(),
            kind,
            fields: current.clone().unwrap_or_default(),
            changed,
        });
        previous = current;
    }
    Ok(out)
}

/// Follows one entity through the changes, in causal order, by the objects it is made of: its
/// own map, made anew each time it comes back from a delete, and the texts inside.
struct Trail<'a> {
    id: &'a str,
    maps: Vec<ObjectId>,
    own: Vec<ObjectId>,
}

impl<'a> Trail<'a> {
    fn new(maps: &[ObjId], id: &'a str) -> Self {
        let maps = maps
            .iter()
            .filter_map(|map| match map {
                ObjId::Id(counter, actor, _) => Some(ObjectId::Id(OpId::new(*counter, actor))),
                ObjId::Root => None,
            })
            .collect();
        Self { id, maps, own: Vec::new() }
    }

    /// Whether `change` wrote anything the entity is made of.
    fn touched_by(&mut self, change: &Change) -> bool {
        let start = change.start_op().get();
        let mut touched = false;
        for (i, op) in change.decode().operations.into_iter().enumerate() {
            let placed = matches!(&op.key, Key::Map(key) if key == self.id) && self.maps.contains(&op.obj);
            if !placed && !self.own.contains(&op.obj) {
                continue;
            }
            touched = true;
            if matches!(op.action, OpType::Make(_)) {
                self.own.push(ObjectId::Id(OpId::new(start + i as u64, change.actor_id())));
            }
        }
        touched
    }
}

/// The fields of the entity `obj` as they stood at `heads`.
fn snapshot_at(
    doc: &AutoCommit,
    entity: Entity,
    obj: &automerge::ObjId,
    heads: &[ChangeHash],
) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    for name in entity.fields() {
        match doc.get_at(obj, *name, heads) {
            // What the user typed is a text object — see `put_text_if_changed` in `vault.rs`.
            // Reading only scalars here left every title and body **blank** in the history.
            Ok(Some((Value::Object(ObjType::Text), text))) => {
                if let Ok(v) = doc.text_at(&text, heads) {
                    fields.insert((*name).to_string(), crate::vault::read_body(v));
                }
            }
            Ok(Some((Value::Scalar(s), _))) => {
                if let Some(v) = scalar_to_string(s.as_ref()) {
                    fields.insert((*name).to_string(), v);
                }
            }
            _ => {}
        }
    }
    fields
}

/// How a field's value reads. Nothing but these appears in these maps today; anything else is
/// skipped rather than given an invented shape.
fn scalar_to_string(s: &ScalarValue) -> Option<String> {
    match s {
        ScalarValue::Str(v) => Some(v.to_string()),
        ScalarValue::Int(v) => Some(v.to_string()),
        ScalarValue::Uint(v) => Some(v.to_string()),
        ScalarValue::Boolean(v) => Some(v.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_told_by_the_first_line_that_changed() {
        let line = changed_line;
        assert_eq!(line("a\nb", "a\nb\n\n  c\nd").as_deref(), Some("c"));
        assert_eq!(line("a\nb\nc", "a\nB\nc").as_deref(), Some("B"));
        assert_eq!(line("a\nb\nc", "a\nc").as_deref(), Some("− b"));
        assert_eq!(line("a\na", "a").as_deref(), Some("− a"));
        assert_eq!(line("a", "```rust\na\n```"), None);
        assert_eq!(line("a", "a"), None);
        assert_eq!(line("", &"가".repeat(80)).unwrap().chars().count(), 61);
    }
}
