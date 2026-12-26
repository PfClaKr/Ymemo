//! The folder tree: turning a flat list of groups into something safe to draw, whatever
//! two devices re-parenting at once left behind.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::Group;

/// Safe parent -> children map, keyed by parent id (`""` = top level) with children sorted
/// by name, whatever its case.
///
/// Concurrent re-parenting on two devices can produce a cycle (A -> B, B -> A); the CRDT
/// keeps both. Rendering that as-is would recurse forever, so any group whose ancestor
/// chain never reaches the root is lifted to the top level.
pub fn group_children(groups: &[Group]) -> HashMap<String, Vec<Group>> {
    let by_id: HashMap<&str, &Group> = groups.iter().map(|g| (g.id.as_str(), g)).collect();
    let mut out: HashMap<String, Vec<Group>> = HashMap::new();
    for g in groups {
        let parent = if reaches_root(&by_id, g) {
            g.parent_id.clone()
        } else {
            String::new()
        };
        out.entry(parent).or_default().push(g.clone());
    }
    for children in out.values_mut() {
        children.sort_by(by_name);
    }
    out
}

/// How folders are listed: by name, whatever its case, with the numbers in it in order, so
/// "Week 2" comes before "Week 10". Two of one name keep their places across a rebuild.
pub fn by_name(a: &Group, b: &Group) -> Ordering {
    natural(&a.name.to_lowercase(), &b.name.to_lowercase())
        .then_with(|| a.name.cmp(&b.name))
        .then_with(|| a.created_at.cmp(&b.created_at))
        .then_with(|| a.id.cmp(&b.id))
}

fn natural(mut a: &str, mut b: &str) -> Ordering {
    // A run of digits by its value, whatever its length: fewer digits is less.
    fn number(s: &str) -> Option<((usize, &str), &str)> {
        let end = s.bytes().take_while(u8::is_ascii_digit).count();
        let digits = s[..end].trim_start_matches('0');
        (end > 0).then_some(((digits.len(), digits), &s[end..]))
    }
    loop {
        let (left, right);
        if let (Some((x, after_x)), Some((y, after_y))) = (number(a), number(b)) {
            if x != y {
                return x.cmp(&y);
            }
            (left, right) = (after_x, after_y);
        } else {
            let (mut x, mut y) = (a.chars(), b.chars());
            match (x.next(), y.next()) {
                (Some(p), Some(q)) if p == q => (left, right) = (x.as_str(), y.as_str()),
                (p, q) => return p.cmp(&q),
            }
        }
        (a, b) = (left, right);
    }
}

/// True when the ancestor chain reaches the top level; false on a cycle or missing parent.
fn reaches_root(by_id: &HashMap<&str, &Group>, g: &Group) -> bool {
    let mut seen: HashSet<&str> = HashSet::from([g.id.as_str()]);
    let mut cur = g.parent_id.as_str();
    while !cur.is_empty() {
        if !seen.insert(cur) {
            return false; // cycle
        }
        match by_id.get(cur) {
            Some(parent) => cur = parent.parent_id.as_str(),
            None => return false, // parent is gone
        }
    }
    true
}

/// Whether `id` is `ancestor` itself or below it — used to reject a drop that would put a
/// group inside its own subtree.
pub fn is_descendant(groups: &[Group], id: &str, ancestor: &str) -> bool {
    if id == ancestor {
        return true;
    }
    let by_id: HashMap<&str, &Group> = groups.iter().map(|g| (g.id.as_str(), g)).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut cur = id;
    while let Some(g) = by_id.get(cur) {
        if !seen.insert(cur) {
            return false; // cycle
        }
        if g.parent_id == ancestor {
            return true;
        }
        if g.parent_id.is_empty() {
            return false;
        }
        cur = g.parent_id.as_str();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_COLOR;

    fn group_at(id: &str, name: &str, parent: &str) -> Group {
        Group {
            id: id.into(),
            name: name.into(),
            parent_id: parent.into(),
            color: DEFAULT_COLOR.into(),
            created_at: 0,
            updated_at: 0,
        }
    }

    /// "apple" comes before "Zebra", as a person sorts them.
    #[test]
    fn folders_are_sorted_whatever_their_case() {
        let named = |name: &str| Group { name: name.into(), ..Group::new(name) };
        let groups = ["Zebra", "apple", "Banana", "가"].map(named);
        let names = |g: &[Group]| g.iter().map(|g| g.name.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!(names(&group_children(&groups)[""]), "apple Banana Zebra 가");
        let store = crate::Store::open_in_memory().unwrap();
        for g in &groups {
            store.upsert_group(g).unwrap();
        }
        assert_eq!(names(&store.list_groups().unwrap()), "apple Banana Zebra 가");
    }

    #[test]
    fn numbers_in_a_name_are_in_order() {
        let mut names = ["주 10", "주 2", "주", "주 02 b", "10", "9", "주 2 a", "a1b10", "a1b9"];
        names.sort_by(|a, b| natural(a, b).then_with(|| a.cmp(b)));
        assert_eq!(names, ["9", "10", "a1b9", "a1b10", "주", "주 2", "주 2 a", "주 02 b", "주 10"]);
    }

    #[test]
    fn group_children_nests_and_sorts() {
        let groups = vec![
            group_at("b", "Work", ""),
            group_at("a", "Home", ""),
            group_at("c", "Inner", "a"),
        ];
        let tree = group_children(&groups);
        let roots: Vec<&str> = tree[""].iter().map(|g| g.id.as_str()).collect();
        assert_eq!(roots, vec!["a", "b"]); // by name: Home < Work
        assert_eq!(tree["a"].len(), 1);
        assert_eq!(tree["a"][0].id, "c");
    }

    /// Two devices making each other the parent forms a cycle; both must be rescued to the
    /// top level so the tree stays renderable.
    #[test]
    fn group_children_breaks_parent_cycles() {
        let groups = vec![group_at("a", "A", "b"), group_at("b", "B", "a")];
        let tree = group_children(&groups);
        let mut roots: Vec<&str> = tree[""].iter().map(|g| g.id.as_str()).collect();
        roots.sort();
        assert_eq!(roots, vec!["a", "b"]); // both rescued
    }

    /// A group whose parent was deleted elsewhere surfaces at the top level, not nowhere.
    #[test]
    fn group_children_rescues_orphans() {
        let groups = vec![group_at("a", "A", "missing-parent")];
        let tree = group_children(&groups);
        assert_eq!(tree[""].len(), 1);
        assert_eq!(tree[""][0].id, "a");
    }

    #[test]
    fn is_descendant_detects_self_and_nested() {
        let groups = vec![group_at("a", "A", ""), group_at("b", "B", "a"), group_at("c", "C", "b")];
        assert!(is_descendant(&groups, "a", "a")); // itself
        assert!(is_descendant(&groups, "c", "a")); // grandchild
        assert!(!is_descendant(&groups, "a", "c")); // not the other way
    }
}
