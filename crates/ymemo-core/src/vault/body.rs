//! The mark that ends a stored body. Without it, words added to the last line and a line added
//! below both go in after the same letter, and a merge could put either one first.

use std::borrow::Cow;

use anyhow::Result;
use automerge::{transaction::Transactable, AutoCommit, ObjId, ReadDoc};

use super::doc::splice_changed_span;
use crate::Memo;

/// A paragraph separator. A build from before this shows it as an empty last line.
pub(crate) const END: char = '\u{2029}';

/// A stored body as it reads. An end mark with nothing but a line or another mark after it is
/// left out; one with words after it (an older build typed there) is a line break.
pub(crate) fn read(mut stored: String) -> String {
    // One mark at the end, or none: every body but those an older build wrote into.
    let words = stored.strip_suffix(END).unwrap_or(&stored).len();
    if !stored[..words].contains(END) {
        stored.truncate(words);
        return stored;
    }
    let mut out = String::with_capacity(stored.len());
    let mut chars = stored.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            END if matches!(chars.peek(), None | Some('\n' | &END)) => {}
            END => out.push('\n'),
            c => out.push(c),
        }
    }
    out
}

/// `memo` with any end mark of its own, pasted from elsewhere, made a plain line break.
pub(super) fn plain(memo: &Memo) -> Cow<'_, Memo> {
    if !memo.body.contains(END) {
        return Cow::Borrowed(memo);
    }
    Cow::Owned(Memo { body: memo.body.replace(END, "\n"), ..memo.clone() })
}

/// Makes the stored text read `new`: words that carry on the last line go before the end mark
/// and lines added below go after it, so the two never compete for one place.
pub(super) fn write(doc: &mut AutoCommit, text: &ObjId, new: &str) -> Result<()> {
    let stored = doc.text(text)?;
    let old = read(stored.clone());
    if old == new {
        return Ok(());
    }
    settle(doc, text, &stored)?;
    let below = new.strip_prefix(old.as_str()).map_or_else(|| last_lines(&old, new), |added| {
        added.find('\n').map(|i| new.len() - added.len() + i)
    });
    let Some(below) = below else { return splice_changed_span(doc, text, &old, new) };
    splice_changed_span(doc, text, &old, &new[..below])?;
    let end = new[..below].chars().count();
    doc.splice_text(text, end + 1, 0, &format!("{}{END}", &new[below..]))?;
    doc.splice_text(text, end, 1, "")?;
    Ok(())
}

/// Where in `new` the lines below begin, when a change to `old` runs through to its end.
fn last_lines(old: &str, new: &str) -> Option<usize> {
    if old.chars().next_back() == new.chars().next_back() {
        return None;
    }
    let same = old.chars().zip(new.chars()).take_while(|(a, b)| a == b);
    let head: usize = same.map(|(c, _)| c.len_utf8()).sum();
    new[head..].find('\n').map(|i| head + i)
}

/// Leaves one end mark, at the end, and every other character where it reads.
fn settle(doc: &mut AutoCommit, text: &ObjId, stored: &str) -> Result<()> {
    if stored.strip_suffix(END).is_some_and(|words| !words.contains(END)) {
        return Ok(());
    }
    let chars: Vec<char> = stored.chars().collect();
    let mut last = chars.len();
    if chars.last() == Some(&END) {
        last -= 1;
    } else {
        doc.splice_text(text, last, 0, &END.to_string())?;
    }
    // From the back, so the places before stay right.
    for i in (0..last).rev().filter(|i| chars[*i] == END) {
        let breaks = !matches!(chars.get(i + 1), None | Some(&'\n' | &END));
        doc.splice_text(text, i, 1, if breaks { "\n" } else { "" })?;
    }
    Ok(())
}
