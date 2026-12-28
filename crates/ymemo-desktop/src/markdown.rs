//! Splitting a memo into the blocks the sticky's read view draws.
//!
//! The memo itself is never touched: what is stored is the markdown the user typed, and this
//! only decides how it is *shown* while the caret is somewhere else. Click into the note and
//! the plain text comes back, markers and all — see `sticky.slint`.
//!
//! A memo is plain writing with marked-off regions in it, the way a chat message is:
//!
//! - ordinary lines are **plain text**. `**stars**` typed in a shopping list are stars.
//! - a bare ` ``` ` fence opens a **markdown region**: inside it the marks mean what they say.
//! - ` ```rust ` and friends open a **code block**, coloured by `highlight.rs`.
//!
//! Marking the formatting off is the point: nobody has to escape anything, and a memo that
//! was never meant to be markdown cannot be reformatted behind the user's back. A memo can
//! also be switched to markdown as a whole, and then every fence in it is code.
//!
//! Slint's own `StyledText` reads a subset of commonmark and covers the inline marks — bold,
//! italic, strikethrough, inline code, links, lists. Headings, code, quotes, rules and tables
//! it does not do, so each is split out here as a block that `read_view.slint` draws.
//!
//! **Keep in step with the phone's `markdown_style.dart`**, which recognises the same subset
//! while typing.

use slint::{ModelRc, VecModel};
use ymemo_core::links::{line_links, Target};
use ymemo_core::title::{fence_tag, Fences, Reading};

use crate::{NoteBlock, TableCell, TableRow};

/// A block of prose, or `None` when Slint's markdown will not read it.
///
/// Parsing here rather than in the `.slint`: `@markdown()` reads the literal it is written
/// with, so a memo — which only exists at runtime — has to arrive as styled text. `text`
/// keeps the markdown it came from: nothing draws it, and it is what the tests read back.
fn parsed(markdown: &str, font_size: f32) -> Option<NoteBlock> {
    let markdown = &crate::hangul::for_slint(markdown);
    let styled = slint::StyledText::from_markdown(&as_meant(markdown)).ok()?;
    Some(NoteBlock { styled, text: markdown.into(), font_size, ..Default::default() })
}

/// `markdown` made ready for Slint where commonmark reads a line as nobody writing a memo
/// means it.
fn as_meant(markdown: &str) -> String {
    let lines: Vec<String> = markdown.lines().map(|l| loose_marks(&shown_label(&linked(l)))).collect();
    lines.join("\n")
}

/// The scheme a link to a memo is drawn with, so a click can tell it from a web address.
pub(crate) const MEMO_LINK: &str = "memo:";
/// The same for a tag.
pub(crate) const TAG_LINK: &str = "tag:";

/// A line of markdown with its bare addresses, `[[memos]]` and `#tags` written as links.
fn linked(line: &str) -> String {
    with_links(line, true, |text| text.to_string())
}

/// `line` with its links made commonmark ones and `rest` done to what stands between them.
fn with_links(line: &str, markdown: bool, rest: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    for link in line_links(line, markdown) {
        let typed = &line[link.range.clone()];
        let (label, to) = match &link.target {
            // `[words](address)` is one already.
            Target::Web(_) if typed.starts_with('[') => continue,
            Target::Web(url) => (typed, url.clone()),
            Target::Memo(name) => (if markdown { name.as_str() } else { typed }, format!("{MEMO_LINK}{name}")),
            Target::Tag(name) => (typed, format!("{TAG_LINK}{name}")),
        };
        out.push_str(&rest(&line[at..link.range.start]));
        out.push_str(&format!("[{}](<{}>)", literal(label), literal(&to)));
        at = link.range.end;
    }
    out + &rest(&line[at..])
}

/// `text` as markdown that says exactly it: every mark in it escaped.
fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `[notice]: tomorrow` is the address of a link in commonmark, and drawn nowhere at all: with
/// its bracket escaped it is the line that was typed.
fn shown_label(line: &str) -> String {
    let start = line.find(|c: char| !(c.is_whitespace() || c.is_ascii_digit() || "-*+.)".contains(c)));
    let label = start.and_then(|at| line[at..].strip_prefix('[').map(|rest| (at, rest)));
    match label {
        Some((at, rest)) if rest.find(']').is_some_and(|end| rest[end..].starts_with("]:")) => {
            format!("{}\\{}", &line[..at], &line[at..])
        }
        _ => line.to_string(),
    }
}

/// Lets `**word(note)**은` be bold: commonmark wants a space or a mark after a pair that ends
/// in punctuation. A zero-width space beside the mark hides the punctuation from it. The
/// phone pairs marks the same way, in `_inlinePattern`.
fn loose_marks(line: &str) -> String {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let sign = |c: Option<char>| c.is_some_and(|c| !c.is_alphanumeric() && !c.is_whitespace());
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at..];
        // What a backslash or backticks hold is not read for marks.
        let skip = match c {
            '\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            '`' => rest[1..].find('`').map_or(1, |end| end + 2),
            _ => 0,
        };
        if skip > 0 {
            out.push_str(&rest[..skip]);
            at += skip;
            continue;
        }
        let mark = ["**", "~~", "*"].into_iter().find(|m| rest.starts_with(m));
        let Some((mark, inner)) = mark.and_then(|m| Some((m, paired(&rest[m.len()..], m)?))) else {
            out.push(c);
            at += c.len_utf8();
            continue;
        };
        let end = at + 2 * mark.len() + inner.len();
        let (first, last) = (inner.chars().next(), inner.chars().next_back());
        out.push_str(mark);
        if sign(first) && word(line[..at].chars().next_back()) {
            out.push('\u{200b}');
        }
        out.push_str(inner);
        if sign(last) && word(line[end..].chars().next()) {
            out.push('\u{200b}');
        }
        out.push_str(mark);
        at = end;
    }
    out
}

/// What stands between an opening `mark` and the one that closes it, when `rest` follows the
/// opening one. Neither may have a space on its inner side.
fn paired<'a>(rest: &'a str, mark: &str) -> Option<&'a str> {
    let tight = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace() && !mark.contains(c));
    if !tight(rest.chars().next()) {
        return None;
    }
    rest.match_indices(mark).map(|(at, _)| &rest[..at]).find(|inner| tight(inner.chars().next_back()))
}

/// One paragraph of a markdown region, as the blocks it takes to draw it.
///
/// Slint reads a **subset** of commonmark, and refuses the whole string over one line it does
/// not know: headings, horizontal rules, block quotes, images, indented code and inline HTML
/// are each enough to do it. So a single `> quote` used to cost every other line around it
/// its bold and its bullets. When the paragraph will not parse it is rebuilt a line at a
/// time: each run of lines that still parses together stays one block, and only the line that
/// stopped it is drawn as it was typed.
///
/// None of this is worth a `diag!`. A memo holding a construct Slint cannot draw is ordinary
/// writing, not a failure, and the note is re-split on **every keystroke** — one line per
/// character typed would push the log's real contents out inside a paragraph.
fn prose_blocks(markdown: &str, font_size: f32, out: &mut Vec<NoteBlock>) {
    if let Some(block) = parsed(markdown, font_size) {
        out.push(block);
        return;
    }
    let mut run: Vec<&str> = Vec::new();
    for line in markdown.lines() {
        run.push(line);
        if parsed(&run.join("\n"), font_size).is_some() {
            continue;
        }
        // This line is what stopped it: hand back the run without it, then the line itself.
        run.pop();
        flush_run(&mut run, font_size, out);
        out.push(plain_block(line, font_size));
    }
    flush_run(&mut run, font_size, out);
}

/// Pushes a run of lines already known to parse, and empties it.
fn flush_run(run: &mut Vec<&str>, font_size: f32, out: &mut Vec<NoteBlock>) {
    if run.is_empty() {
        return;
    }
    let text = run.join("\n");
    run.clear();
    // The `unwrap_or_else` cannot fire — the run parsed on the way in — and a note is not
    // worth a panic if it ever did.
    out.push(parsed(&text, font_size).unwrap_or_else(|| plain_block(&text, font_size)));
}

/// A block of writing that is not in a markdown region: shown exactly as it was typed, its
/// links apart.
fn plain_block(text: &str, font_size: f32) -> NoteBlock {
    let text = &crate::hangul::for_slint(text);
    let styled = plain_links(text)
        .and_then(|markdown| slint::StyledText::from_markdown(&markdown).ok())
        .unwrap_or_else(|| slint::StyledText::from_plain_text(text));
    NoteBlock { styled, text: text.into(), font_size, ..Default::default() }
}

/// Plain writing as markdown that draws the same with its links in it; `None` without any.
/// Commonmark drops the spaces a line starts with and ends a paragraph at an empty one, so
/// both are held by spaces it does not count.
fn plain_links(text: &str) -> Option<String> {
    if text.lines().all(|l| line_links(l, false).is_empty()) {
        return None;
    }
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let words = line.trim_start();
            let indent = line[..line.len() - words.len()].replace('\t', "    ");
            let held = "\u{a0}".repeat(indent.chars().count().max(usize::from(words.is_empty())));
            held + &with_links(words, false, literal)
        })
        .collect();
    Some(lines.join("\n"))
}

/// A block of code, drawn as it was typed.
///
/// `lang` is whatever followed the opening fence. Naming a language colours the block, the
/// way it does in a chat box; naming nothing — or something this build does not know — leaves
/// it plain, which is what a fence has always done. `lines` empty means "draw `text` as it
/// is", so the two never disagree about what the block says.
fn code_block(text: &str, lang: &str) -> NoteBlock {
    NoteBlock {
        text: crate::hangul::for_slint(text).into(),
        code: true,
        lines: ModelRc::new(VecModel::from(crate::highlight::lines(text, lang))),
        font_size: BODY_FONT_PX,
        ..Default::default()
    }
}

/// Body font size (logical px) the block sizes are measured against.
/// **Must match the body `font-size` in `ui/sticky.slint`.**
const BODY_FONT_PX: f32 = 13.0;

/// How much bigger a heading is than the body, by level (1..6).
/// **Keep in step with `_headingScale` in `markdown_style.dart`.**
const HEADING_SCALE: [f32; 6] = [1.45, 1.30, 1.18, 1.10, 1.05, 1.0];

/// The room above a block that does not carry straight on from the last one.
const GAP: f32 = 4.0;

/// Splits a memo body into blocks to draw, in order; `markdown` when all of it is.
///
/// Consecutive lines stay in one block so the text wraps as one paragraph rather than one
/// stiff line per newline. What each run of lines becomes is decided by the fence it is in —
/// see the note at the top of this file.
pub(crate) fn blocks(body: &str, markdown: bool) -> Vec<NoteBlock> {
    let mut out = Vec::new();
    let mut held: Vec<(usize, &str)> = Vec::new();
    let mut fences = Fences::new(markdown);
    // What the lines being held are, and the language of the fence they are in.
    let mut holding = if markdown { Reading::Markdown } else { Reading::Plain };
    let mut lang = "";
    let mut open = false;

    for (n, line) in body.lines().enumerate() {
        match fences.past(line) {
            Some(reading) => {
                holding = reading;
                held.push((n, line));
            }
            None => {
                // An empty code block someone deliberately opened is worth showing as empty.
                if open && held.is_empty() && (markdown || !lang.is_empty()) {
                    holding = Reading::Code;
                }
                close(&mut held, holding, lang, &mut out);
                open = !open;
                lang = if open { fence_tag(line).unwrap_or("") } else { "" };
                holding = Reading::Plain;
            }
        }
    }
    // A fence left open holds what it has rather than throwing it away — it is being typed.
    if open && held.is_empty() && (markdown || !lang.is_empty()) {
        holding = Reading::Code;
    }
    close(&mut held, holding, lang, &mut out);
    if out.iter().all(|b| b.blank) {
        out.clear();
    }
    // Blank lines are as tall as they are typed, so a photo standing on them fits.
    let mut follows = false;
    for block in &mut out {
        block.above = if follows && !block.blank { GAP } else { 0.0 };
        follows = !block.blank;
    }
    out
}

/// Turns the lines held into blocks, by how they are read.
fn close(held: &mut Vec<(usize, &str)>, reading: Reading, lang: &str, out: &mut Vec<NoteBlock>) {
    let lines = std::mem::take(held);
    match reading {
        Reading::Markdown => markdown_blocks(&lines, 0, out),
        Reading::Code => out.push(code_block(&join(&lines), lang)),
        // Writing outside any fence: one block, exactly as typed.
        Reading::Plain if lines.iter().any(|(_, l)| !l.trim().is_empty()) => {
            out.push(plain_block(&join(&lines), BODY_FONT_PX));
        }
        Reading::Plain => {}
    }
}

fn join(lines: &[(usize, &str)]) -> String {
    lines.iter().map(|(_, l)| *l).collect::<Vec<_>>().join("\n")
}

/// Lines of markdown, each with its number in the memo, as blocks inside `depth` quotes.
fn markdown_blocks(lines: &[(usize, &str)], depth: i32, out: &mut Vec<NoteBlock>) {
    let from = out.len();
    let mut para: Vec<&str> = Vec::new();
    fn flush(lines: &mut Vec<&str>, out: &mut Vec<NoteBlock>) {
        if !lines.is_empty() {
            prose_blocks(&lines.join("\n"), BODY_FONT_PX, out);
        }
        lines.clear();
    }
    let mut at = 0;
    while let Some(&(_, line)) = lines.get(at) {
        // A blank line ends a paragraph, which is what it means in markdown and what keeps a
        // line Slint refuses from dragging the paragraph on the other side of the gap down
        // with it. More than one is room left on purpose, by hand or for a photo.
        let blank = lines[at..].iter().take_while(|(_, l)| l.trim().is_empty()).count();
        if blank > 0 {
            flush(&mut para, out);
            if blank > 1 {
                let gap = |(n, _): &(usize, &str)| NoteBlock {
                    blank: true,
                    line: *n as i32,
                    font_size: BODY_FONT_PX,
                    ..Default::default()
                };
                out.extend(lines[at..at + blank].iter().map(gap));
            }
            at += blank;
            continue;
        }
        let inner = |l| if depth < MOST_QUOTED { unquoted(l) } else { None };
        let quoted: Vec<_> = lines[at..].iter().map_while(|(n, l)| Some((*n, inner(l)?))).collect();
        if !quoted.is_empty() {
            flush(&mut para, out);
            at += quoted.len();
            markdown_blocks(&quoted, depth + 1, out);
            continue;
        }
        if is_rule(line) {
            flush(&mut para, out);
            out.push(NoteBlock { rule: true, text: line.into(), font_size: BODY_FONT_PX, ..Default::default() });
            at += 1;
            continue;
        }
        if let Some((block, used)) = table(&lines[at..]) {
            flush(&mut para, out);
            out.push(block);
            at += used;
            continue;
        }
        at += 1;
        match heading_level(line) {
            0 => para.push(line),
            level => {
                flush(&mut para, out);
                let title = line[level + 1..].trim();
                // A heading with nothing after the hashes is nothing to draw — and wrapped
                // in the `**` below it would be `****`, which commonmark reads as a
                // horizontal rule and Slint then refuses outright.
                if title.is_empty() {
                    continue;
                }
                // Bold, because Slint's markdown has no headings of its own; the size is
                // what actually says "heading" and the weight keeps it from reading as a
                // paragraph that happens to be large.
                prose_blocks(
                    &format!("**{}**", escape(title)),
                    BODY_FONT_PX * HEADING_SCALE[level - 1],
                    out,
                );
            }
        }
    }
    flush(&mut para, out);
    for block in &mut out[from..] {
        block.quote = block.quote.max(depth);
    }
}

/// Quotes inside quotes that are drawn as such; a pasted line of nothing but `>` has no end.
const MOST_QUOTED: i32 = 6;

/// What a `>` line quotes; `None` for any other line. **As `unquoted` in the phone's
/// `markdown_style.dart`**, like the three below.
fn unquoted(line: &str) -> Option<&str> {
    let inner = line.trim_start().strip_prefix('>')?;
    Some(inner.strip_prefix(' ').unwrap_or(inner))
}

/// `---`, `***` or `___`: a line across the note.
fn is_rule(line: &str) -> bool {
    let line = line.trim();
    let mark = line.chars().next().filter(|c| "-*_".contains(*c));
    mark.is_some_and(|m| {
        line.chars().all(|c| c == m || c == ' ') && line.chars().filter(|c| *c == m).count() >= 3
    })
}

/// The cells of a table's line, when it could be one. `\|` is a bar that divides nothing.
fn cells(line: &str) -> Option<Vec<String>> {
    if !line.contains('|') {
        return None;
    }
    let line = line.trim();
    let mut out = vec![String::new()];
    let mut chars = line.strip_prefix('|').unwrap_or(line).chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => out.last_mut()?.extend(chars.next()),
            '|' if chars.peek().is_none() => {}
            '|' => out.push(String::new()),
            c => out.last_mut()?.push(c),
        }
    }
    Some(out.iter().map(|c| c.trim().to_string()).collect())
}

/// How each column stands (-1 left, 0 middle, 1 right), from the `|---|:-:|` under a header.
fn columns(line: &str) -> Option<Vec<i32>> {
    let column = |cell: &String| {
        let marks = cell.strip_prefix(':').unwrap_or(cell);
        let marks = marks.strip_suffix(':').unwrap_or(marks);
        let sound = !marks.is_empty() && marks.bytes().all(|b| b == b'-');
        sound.then_some(match (cell.starts_with(':'), cell.ends_with(':')) {
            (true, true) => 0,
            (false, true) => 1,
            _ => -1,
        })
    };
    cells(line)?.iter().map(column).collect()
}

/// A table at the top of `lines`, and how many of them it takes.
fn table(lines: &[(usize, &str)]) -> Option<(NoteBlock, usize)> {
    let head = cells(lines.first()?.1)?;
    let stands = columns(lines.get(1)?.1).filter(|c| c.len() == head.len())?;
    let body = lines[2..].iter().map_while(|(_, l)| cells(l));
    let rows: Vec<Vec<String>> = std::iter::once(head).chain(body).collect();

    // A column gets room by its longest cell, within reason: one long remark must not leave
    // the rest a letter wide.
    let widest = |i: usize| rows.iter().filter_map(|r| r.get(i)).map(|c| width_of(c)).max().unwrap_or(0);
    let shares: Vec<f32> = (0..stands.len()).map(|i| widest(i).clamp(4, 24) as f32).collect();
    let all: f32 = shares.iter().sum();

    let drawn = rows.iter().enumerate().map(|(n, row)| {
        let cell = |i: usize| {
            let text = row.get(i).map_or("", String::as_str);
            let bold = format!("**{}**", escape(text));
            let markdown = if n == 0 && !text.is_empty() { &bold } else { text };
            let block = parsed(markdown, BODY_FONT_PX).unwrap_or_else(|| plain_block(text, BODY_FONT_PX));
            TableCell { styled: block.styled, share: shares[i] / all, stands: stands[i] }
        };
        let cells: Vec<TableCell> = (0..stands.len()).map(cell).collect();
        TableRow { cells: ModelRc::new(VecModel::from(cells)) }
    });
    let block = NoteBlock {
        rows: ModelRc::new(VecModel::from(drawn.collect::<Vec<_>>())),
        text: join(&lines[..rows.len() + 1]).into(),
        font_size: BODY_FONT_PX,
        ..Default::default()
    };
    Some((block, rows.len() + 1))
}

/// Roughly how wide `text` is drawn, in Latin letters: a Korean one is two.
fn width_of(text: &str) -> usize {
    text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// 1..6 for a heading line, 0 for anything else.
///
/// `#` with no space after it is not a heading — `#tag` is a word, not a title — and seven
/// hashes is not one either.
fn heading_level(line: &str) -> usize {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return 0;
    }
    if line.as_bytes().get(hashes) == Some(&b' ') {
        hashes
    } else {
        0
    }
}

/// A heading's text, made ready to stand inside `**`: bold of its own is taken as said, since
/// all of it is bold, and a lone `**` is kept as typed or it would close the wrapper.
fn escape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("**") {
        out.push_str(&before.replace('\\', "\\\\"));
        match after.split_once("**") {
            Some((bold, then)) if !bold.is_empty() && bold.trim() == bold => {
                out.push_str(&bold.replace('\\', "\\\\"));
                rest = then;
            }
            _ => {
                out.push_str("\\*\\*");
                rest = after;
            }
        }
    }
    out + &rest.replace('\\', "\\\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every block as (text, is-code), so a test can say what the memo turned into.
    fn parts(body: &str) -> Vec<(String, bool)> {
        blocks(body, false)
            .into_iter()
            .map(|b| (b.text.to_string(), b.code))
            .collect()
    }

    /// Writing outside a fence is writing: the marks are characters, not instructions.
    #[test]
    fn code_on_a_line_of_its_own_is_not_a_fence() {
        let body = "run\n```npm install```\nthen this";
        assert_eq!(parts(body), [(body.to_string(), false)]);
        assert_eq!(fence_tag("  ```rust "), Some("rust"));
        assert_eq!(fence_tag("````"), Some(""));
        assert_eq!(fence_tag("``x"), None);
    }

    #[test]
    fn ordinary_lines_are_left_exactly_as_typed() {
        let got = blocks("buy **milk**\nand *bread*", false);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text.to_string(), "buy **milk**\nand *bread*");
        assert_eq!(got[0].styled, slint::StyledText::from_plain_text("buy **milk**\nand *bread*"));
    }

    /// A bare fence is where the marks start meaning something.
    #[test]
    fn a_bare_fence_is_a_markdown_region() {
        let got = blocks("plain\n```\nbuy **milk**\n```\nplain again", false);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].text.to_string(), "plain");
        assert_eq!(got[0].styled, slint::StyledText::from_plain_text("plain"));
        // The middle one was parsed rather than taken as written.
        assert_eq!(got[1].text.to_string(), "buy **milk**");
        assert_ne!(got[1].styled, slint::StyledText::from_plain_text("buy **milk**"));
        assert_eq!(got[2].text.to_string(), "plain again");
    }

    /// A fence that names a language is code, not markdown.
    #[test]
    fn a_named_fence_is_a_code_block() {
        assert_eq!(
            parts("before\n```rust\nfn main() {}\n```\nafter"),
            [
                ("before".to_string(), false),
                ("fn main() {}".to_string(), true),
                ("after".to_string(), false),
            ]
        );
    }

    /// Two code blocks in a row, each in its own language, with writing between them.
    #[test]
    fn regions_follow_one_another() {
        let got = parts("```\nmd here\n```\ntext\n```c\nint x;\n```\n```html\n<b>hi</b>\n```\ntail");
        assert_eq!(
            got,
            [
                ("md here".to_string(), false),
                ("text".to_string(), false),
                ("int x;".to_string(), true),
                ("<b>hi</b>".to_string(), true),
                ("tail".to_string(), false),
            ]
        );
    }

    #[test]
    fn an_unclosed_fence_keeps_the_rest_rather_than_dropping_it() {
        assert_eq!(
            parts("prose\n```rust\nstill code\nand this"),
            [
                ("prose".to_string(), false),
                ("still code\nand this".to_string(), true),
            ]
        );
        // And a bare one keeps it as markdown.
        assert_eq!(parts("```\n# Title"), [("**Title**".to_string(), false)]);
    }

    /// A heading is only a heading inside a markdown region, and is drawn larger there.
    #[test]
    fn a_heading_is_its_own_block_and_bigger() {
        let got = blocks("```\n# Title\nbody\n```", false);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].text.to_string(), "**Title**");
        assert!(got[0].font_size > got[1].font_size);
        // Outside a region it is just a line that starts with a hash.
        let outside = blocks("# Title", false);
        assert_eq!(outside.len(), 1);
        assert_eq!(outside[0].text.to_string(), "# Title");
        assert_eq!(outside[0].font_size, BODY_FONT_PX);
    }

    /// `#tag` is a word and `#######` is too deep; neither is a title.
    #[test]
    fn only_a_real_heading_is_a_heading() {
        assert_eq!(heading_level("#tag"), 0);
        assert_eq!(heading_level("####### deep"), 0);
        assert_eq!(heading_level("###### six"), 6);
    }

    /// A heading is wrapped in `**` to make it bold, so its own asterisks must not close it.
    #[test]
    fn a_heading_cannot_break_out_of_its_own_wrapper() {
        let got = blocks("```\n# a ** b\n```", false);
        assert_eq!(got[0].text.to_string(), "**a \\*\\* b**");
    }

    /// Bold inside a heading, as pasted text often has it, showed its asterisks.
    #[test]
    fn bold_in_a_heading_is_not_written_out() {
        assert_eq!(parts("```\n# **Title**\n```"), [("**Title**".to_string(), false)]);
        assert_eq!(parts("```\n# 1. **a** and b\n```"), [("**1. a and b**".to_string(), false)]);
        assert_eq!(escape("2 ** 3 ** 4"), "2 \\*\\* 3 \\*\\* 4");
        assert_eq!(escape("a****b"), "a\\*\\*\\*\\*b");
    }

    /// A line Slint's markdown cannot read costs only itself.
    ///
    /// It reads a subset, and refuses the whole string over one line outside it — so the
    /// paragraph is rebuilt around the offending line rather than given up on.
    #[test]
    fn one_line_slint_cannot_read_does_not_flatten_the_rest() {
        for bad in ["![img](x.png)", "<b>tag</b>", "#"] {
            let body = format!("```\nbefore **bold**\n\n{bad}\n\nafter **bold**\n```");
            let got = blocks(&body, false);
            // The bad line is there, exactly as typed, drawn plain.
            let plain = got
                .iter()
                .find(|b| b.text == bad)
                .unwrap_or_else(|| panic!("{bad} should survive as its own block"));
            assert_eq!(plain.styled, slint::StyledText::from_plain_text(bad), "{bad}");
            // And the writing around it is still markdown.
            for side in ["before **bold**", "after **bold**"] {
                let b = got
                    .iter()
                    .find(|b| b.text == side)
                    .unwrap_or_else(|| panic!("{side} should stay its own block next to {bad}"));
                assert_ne!(b.styled, slint::StyledText::from_plain_text(side), "{bad}");
            }
        }
    }

    /// Every character of a paragraph comes back out, whatever Slint made of it.
    #[test]
    fn nothing_is_dropped_when_a_paragraph_is_rebuilt() {
        let body = "```\n# Title\n> quote\nplain **bold**\n---\ntail\n```";
        let joined: Vec<String> = blocks(body, false).iter().map(|b| b.text.to_string()).collect();
        assert_eq!(joined.join("\n"), "**Title**\nquote\nplain **bold**\n---\ntail");
    }

    /// `# ` with nothing after it is an empty heading, not a horizontal rule.
    ///
    /// Wrapped in the `**` that makes a heading bold it came out as `****`, which commonmark
    /// reads as a rule — so the block was refused and the note drew four asterisks.
    #[test]
    fn a_heading_with_no_words_draws_nothing() {
        assert!(blocks("```\n# \n```", false).is_empty());
        let got = blocks("```\n# \nbody\n```", false);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text.to_string(), "body");
    }

    /// Blank lines alone are not a paragraph; an empty memo draws nothing.
    #[test]
    fn nothing_to_show_is_no_blocks() {
        assert!(blocks("", false).is_empty());
        assert!(blocks("\n\n\n", false).is_empty());
        assert!(blocks("```\n\n```", false).is_empty());
    }

    /// Markdown reads `[a]: b` as the address of a link used elsewhere, and draws nothing.
    #[test]
    fn a_line_like_a_link_definition_is_still_drawn() {
        for line in ["[공지]: 내일", "  [a]: b", "- [공지]: 내일", "말\n\n[a]: b", "1. [a]: b"] {
            let drawn = drawn(line);
            assert!(drawn.contains("]: "), "{line:?} came out as {drawn}");
        }
        // A link stays one, and code as it is.
        assert!(!drawn("[a](http://b): c").contains("]("));
        assert!(drawn("`x[a]: b`").contains("x[a]: b\""));
    }

    /// Commonmark ends no bold between a bracket and a letter, where Korean puts a particle.
    #[test]
    fn bold_that_ends_in_a_bracket_or_quote_may_run_into_a_word() {
        for line in ["**중요(필독)**은", "값은**\"5\"**다", "~~취소(보류)~~됨", "*a.*는", "a **b.**c d"] {
            let drawn = drawn(line);
            assert!(!drawn.contains('*') && !drawn.contains('~'), "{line:?} came out as {drawn}");
        }
        assert!(drawn("`a**(b)**c`").contains("\"a**(b)**c\""));
        assert!(drawn("2 ** 3 ** 4").contains("2 ** 3 ** 4"));
    }

    fn drawn(line: &str) -> String {
        let blocks = blocks(&format!("```\n{line}\n```"), false);
        format!("{:?}", blocks.iter().map(|b| b.styled.clone()).collect::<Vec<_>>())
    }

    /// What of a block a test about shapes looks at.
    fn shapes(body: &str) -> Vec<String> {
        use slint::Model;
        let said = |b: NoteBlock| match () {
            _ if b.blank => format!("blank {}", b.line),
            _ if b.rule => "rule".to_string(),
            _ if b.rows.row_count() > 0 => format!("table {}", b.rows.row_count()),
            _ if b.code => format!("code {}", b.text),
            _ => format!("{}{}", ">".repeat(b.quote as usize), b.text),
        };
        blocks(body, true).into_iter().map(said).collect()
    }

    #[test]
    fn a_memo_can_be_markdown_from_end_to_end() {
        assert_eq!(shapes("# T\nbody\n```\n# code\n```\ntail"), ["**T**", "body", "code # code", "tail"]);
        assert_eq!(shapes("```\n```"), ["code "]);
        assert_eq!(shapes("```\nstill"), ["code still"]);
        assert!(blocks("# T", true)[0].font_size > BODY_FONT_PX);
    }

    #[test]
    fn quotes_and_rules_are_blocks() {
        assert_eq!(shapes("a\n> b\n>c\n>> d\n> # e\nf"), ["a", ">b\nc", ">>d", ">**e**", "f"]);
        assert_eq!(shapes("a\n---\n* * *\n--\n-*-"), ["a", "rule", "rule", "--\n-*-"]);
        assert_eq!(shapes(">"), Vec::<String>::new());
    }

    /// A photo stands on blank lines, so the ones it was given have to be there.
    #[test]
    fn more_than_one_blank_line_is_room() {
        assert_eq!(shapes("a\n\nb"), ["a", "b"]);
        assert_eq!(shapes("a\n\n\nb"), ["a", "blank 1", "blank 2", "b"]);
        assert!(shapes("\n\n\n").is_empty());
    }

    #[test]
    fn a_table_needs_its_second_line() {
        assert_eq!(shapes("|a|b|\n|--|:-:|\n|1|2|\n|3|\ntail"), ["table 3", "tail"]);
        assert_eq!(shapes("a | b\n1 | 2"), ["a | b\n1 | 2"]);
        assert_eq!(shapes("|a|b|\n|--|"), ["|a|b|\n|--|"]);
        assert_eq!(cells(r"| a\|b | c |"), Some(vec!["a|b".into(), "c".into()]));
        assert_eq!(columns("|:--|--:|:-:|-|"), Some(vec![-1, 1, 0, -1]));
        assert_eq!(columns("|a|-|"), None);
    }

    #[test]
    fn links_are_links_wherever_they_are_written() {
        let plain = |s: &str| format!("{:?}", blocks(s, false)[0].styled);
        assert!(plain("보기 https://a.com/x_y_z").contains("\"https://a.com/x_y_z\")"));
        assert!(plain("[[회의 & <록>]]").contains("\"memo:회의 & <록>\")"));
        assert!(plain("#할일 **x**").contains("\"tag:할일\")") && plain("#할일 **x**").contains("#할일 **x**"));
        // As typed, whatever commonmark would do with it.
        let typed = "  - a  b\n\n1. #태그\n\t> q";
        let drawn = plain(typed);
        assert!(drawn.contains("\"\\u{a0}\\u{a0}- a  b\"") && drawn.contains("\"1. #태그\""), "{drawn}");
        assert!(!plain("no links").contains("http"));
        // Inside marks, in code, and one that is written out already.
        assert!(drawn_md("**https://a.com** [[b]]").contains("\"memo:b\")"));
        assert!(!drawn_md("`https://a.com`").contains("\"https://a.com\")"));
        assert!(drawn_md("[x](https://a.com)").contains("(0..1, \"https://a.com\")"));
    }

    fn drawn_md(line: &str) -> String {
        format!("{:?}", blocks(line, true)[0].styled)
    }
}
