//! The line a memo is named by, for the lists of both apps and the files of an export.

/// What a fence line names, "" for a bare one; `None` when it is no fence. With backticks
/// further on it is code on its own line, "```npm i```": read as a fence it vanished from the
/// note. **Same rule as `fenceTag` in the phone's `markdown_style.dart`.**
pub fn fence_tag(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let tag = line.starts_with("```").then(|| line.trim_start_matches('`').trim())?;
    (!tag.contains('`')).then_some(tag)
}

/// The line a title is taken from, as it should read rather than as it was typed.
///
/// The only difference between the two is a heading's hashes, and only **inside a markdown
/// region**: there `# 회의록` is drawn as a heading saying 회의록, so that is what the memo is
/// called. Outside one — and inside a fence that named a language — a hash is a character
/// like any other and stays, because that is what the read view draws.
pub fn title_line(text: &str) -> &str {
    // `Some(true)` inside a bare fence, `Some(false)` inside one that named a language.
    // The same walk the desktop's `markdown::blocks` does, and it has to stay the same walk.
    let mut fence: Option<bool> = None;
    for line in text.lines() {
        if let Some(tag) = fence_tag(line) {
            fence = if fence.is_some() { None } else { Some(tag.is_empty()) };
            continue;
        }
        // Stripped before it is trimmed: a heading starts its line, and `# ` has to still have
        // its space when the hashes are counted.
        let named = if fence == Some(true) { strip_heading(line) } else { line }.trim();
        // A line with nothing left to it — a heading with no words — names nothing, so the
        // search goes on to the line below rather than leaving the memo blank.
        if !named.is_empty() {
            return named;
        }
    }
    ""
}

/// `# Title` -> `Title`. Anything that is not a heading comes back whole.
///
/// The same rule the desktop's `markdown::heading_level` reads one by, so a line drawn as a heading is
/// exactly a line named after its words.
fn strip_heading(line: &str) -> &str {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if hashes == 0 || hashes > 6 || line.as_bytes().get(hashes) != Some(&b' ') {
        return line;
    }
    line[hashes + 1..].trim_start()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The read view draws an indented hash as it is typed, so it is part of the name.
    #[test]
    fn an_indented_hash_is_not_a_heading() {
        assert_eq!(title_line("```\n  # note\n```"), "# note");
        assert_eq!(title_line("```\n#  note\n```"), "note");
    }
}
