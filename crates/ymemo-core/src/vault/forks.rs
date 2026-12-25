//! Two changes with one number: what a log that went on past a damaged record, or was put
//! back from an old backup, leaves in the vault. Automerge refuses the whole set over one
//! such pair, which left every device sharing the vault unable to open it.

use std::collections::{HashMap, HashSet};

use automerge::{ActorId, Change, ChangeHash};

/// `changes` without the forks: of two changes one actor numbered alike, the one with more
/// written on top of it stays. Every device holding the same logs picks the same one.
pub(super) fn without_forks(changes: Vec<Change>) -> Vec<Change> {
    let mut slots: HashMap<(&ActorId, u64), ChangeHash> = HashMap::new();
    let forked = changes
        .iter()
        .any(|c| *slots.entry((c.actor_id(), c.seq())).or_insert(c.hash()) != c.hash());
    if !forked {
        return changes;
    }

    let all: HashMap<ChangeHash, &Change> = changes.iter().map(|c| (c.hash(), c)).collect();
    let mut children: HashMap<ChangeHash, Vec<ChangeHash>> = HashMap::new();
    for (hash, change) in &all {
        for dep in change.deps() {
            children.entry(*dep).or_default().push(*hash);
        }
    }
    // What is built on something nobody has can never be applied, so it claims no number.
    let mut gone = HashSet::new();
    for missing in children.keys().filter(|dep| !all.contains_key(*dep)) {
        gone.extend(built_on(*missing, &children, &gone));
    }

    // Older first, so what stood on a loser is gone before its own number is looked at.
    let mut order: Vec<&Change> = all.values().copied().collect();
    order.sort_by_key(|c| (c.start_op(), c.hash()));
    let mut rivals: HashMap<(&ActorId, u64), Vec<ChangeHash>> = HashMap::new();
    for c in &order {
        rivals.entry((c.actor_id(), c.seq())).or_default().push(c.hash());
    }
    for c in &order {
        let alive: Vec<ChangeHash> = rivals[&(c.actor_id(), c.seq())]
            .iter()
            .filter(|hash| !gone.contains(*hash))
            .copied()
            .collect();
        if alive.len() < 2 {
            continue;
        }
        let branches: Vec<_> = alive.iter().map(|h| (built_on(*h, &children, &gone), *h)).collect();
        let kept = branches.iter().map(|(b, hash)| (b.len(), *hash)).max().map(|(_, hash)| hash);
        for (branch, hash) in branches {
            if Some(hash) != kept {
                gone.extend(branch);
            }
        }
    }
    crate::diag!("the logs disagree: {} change(s) of {} left out", gone.len(), all.len());
    changes.into_iter().filter(|c| !gone.contains(&c.hash())).collect()
}

/// `root` and everything written on top of it, less what is already `gone`.
fn built_on(
    root: ChangeHash,
    children: &HashMap<ChangeHash, Vec<ChangeHash>>,
    gone: &HashSet<ChangeHash>,
) -> HashSet<ChangeHash> {
    let mut found = HashSet::from([root]);
    let mut next = vec![root];
    while let Some(hash) = next.pop() {
        for child in children.get(&hash).into_iter().flatten() {
            if !gone.contains(child) && found.insert(*child) {
                next.push(*child);
            }
        }
    }
    found
}
