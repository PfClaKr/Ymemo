//! The line a memo is named by, for the lists of both apps and the files of an export.

/// What a fence line names, "" for a bare one; `None` when it is no fence. With backticks
/// further on it is code on its own line, "```npm i```": read as a fence it vanished from the
/// note. **Same rule as `fenceTag` in the phone's `markdown_style.dart`.**
pub fn fence_tag(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let tag = line.starts_with("```").then(|| line.trim_start_matches('`').trim())?;
    (!tag.contains('`')).then_some(tag)
}

/// How a line of a memo is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Plain,
    Markdown,
    Code,
}

/// The fences of a memo, walked a line at a time.
pub struct Fences {
    /// The whole memo is markdown, and then every fence is code.
    markdown: bool,
    open: Option<Reading>,
}

impl Fences {
    pub fn new(markdown: bool) -> Self {
        Self { markdown, open: None }
    }

    /// Goes past `line` and says how it is read; `None` for a fence line itself.
    pub fn past(&mut self, line: &str) -> Option<Reading> {
        if let Some(tag) = fence_tag(line) {
            let inside = if tag.is_empty() && !self.markdown { Reading::Markdown } else { Reading::Code };
            self.open = if self.open.is_some() { None } else { Some(inside) };
            return None;
        }
        let outside = if self.markdown { Reading::Markdown } else { Reading::Plain };
        Some(self.open.unwrap_or(outside))
    }
}

/// The line a title is taken from, as it should read rather than as it was typed.
///
/// The only difference between the two is a heading's hashes, and only where the memo is
/// markdown: there `# 회의록` is drawn as a heading saying 회의록, so that is what it is called.
pub fn title_line(text: &str, markdown: bool) -> &str {
    let mut fences = Fences::new(markdown);
    for line in text.lines() {
        let Some(reading) = fences.past(line) else { continue };
        // Stripped before it is trimmed: a heading starts its line, and `# ` has to still have
        // its space when the hashes are counted.
        let named = if reading == Reading::Markdown { strip_heading(line) } else { line }.trim();
        // A line with nothing left to it — a heading with no words — names nothing, so the
        // search goes on to the line below rather than leaving the memo blank.
        if !named.is_empty() {
            return named;
        }
    }
    ""
}

/// The title a memo takes from its writing until somebody names it.
pub fn derive_title(text: &str, markdown: bool) -> String {
    title_line(text, markdown).chars().take(40).collect()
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
        assert_eq!(title_line("```\n  # note\n```", false), "# note");
        assert_eq!(title_line("```\n#  note\n```", false), "note");
    }

    #[test]
    fn a_memo_that_is_all_markdown_is_named_by_its_heading() {
        assert_eq!(title_line("# 회의록\n본문", true), "회의록");
        assert_eq!(title_line("# 회의록\n본문", false), "# 회의록");
        assert_eq!(title_line("```\n# code\n```", true), "# code");
    }
}
