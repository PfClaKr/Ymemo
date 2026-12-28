//! What in a memo leads somewhere: web addresses, `[[other memos]]` and `#tags`.
//!
//! **Same rules as the phone's `links.dart`**: a memo has to lead to the same places on both.

use std::ops::Range;

use crate::title::{derive_title, title_line, Fences, Reading};
use crate::Memo;

/// Where a link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An `http(s)` address, ready to open.
    Web(String),
    /// Another memo, by its title.
    Memo(String),
    /// A tag, without its `#`.
    Tag(String),
}

/// One link, as the bytes of the text it is written in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub target: Target,
}

/// Every link in a memo's body, in order. Code has none.
pub fn links(body: &str, markdown: bool) -> Vec<Link> {
    let mut out = Vec::new();
    let mut fences = Fences::new(markdown);
    let mut at = 0;
    for line in body.split('\n') {
        if let Some(reading) = fences.past(line).filter(|r| *r != Reading::Code) {
            let found = line_links(line, reading == Reading::Markdown);
            out.extend(found.into_iter().map(|l| Link {
                range: l.range.start + at..l.range.end + at,
                target: l.target,
            }));
        }
        at += line.len() + 1;
    }
    out
}

/// The link the byte `at` stands in or beside.
pub fn link_at(body: &str, markdown: bool, at: usize) -> Option<Target> {
    links(body, markdown).into_iter().find(|l| l.range.start <= at && at <= l.range.end).map(|l| l.target)
}

/// The links on one line; `markdown` also reads `[words](address)` and skips `code`.
pub fn line_links(line: &str, markdown: bool) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    let mut at = 0;
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at..];
        if markdown && c == '\\' {
            at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if markdown && c == '`' {
            at += rest[1..].find('`').map_or(1, |end| end + 2);
            continue;
        }
        let before = line[..at].chars().next_back();
        let found = match c {
            '[' => memo_link(rest).or_else(|| if markdown { labelled(rest) } else { None }),
            '#' => tag(rest, before),
            'h' | 'H' | 'w' | 'W' => address(rest, before),
            _ => None,
        };
        match found {
            Some((len, target)) => {
                // Labelled, and leading nowhere this app opens: passed over whole.
                if let Some(target) = target {
                    out.push(Link { range: at..at + len, target });
                }
                at += len;
            }
            None => at += c.len_utf8(),
        }
    }
    out
}

type Found = Option<(usize, Option<Target>)>;

/// `[[title]]`.
fn memo_link(rest: &str) -> Found {
    let inner = rest.strip_prefix("[[")?;
    let end = inner.find(['[', ']'])?;
    let name = inner[..end].trim();
    (inner[end..].starts_with("]]") && !name.is_empty())
        .then(|| (end + 4, Some(Target::Memo(name.to_string()))))
}

/// `[words](address)`.
fn labelled(rest: &str) -> Found {
    let middle = rest.find("](").filter(|at| *at > 1 && !rest[1..*at].contains(['[', ']']))?;
    let target = &rest[middle + 2..];
    let end = target.find(|c: char| c == ')' || c.is_whitespace())?;
    if end == 0 || !target[end..].starts_with(')') {
        return None;
    }
    Some((middle + 2 + end + 1, web(&target[..end]).map(Target::Web)))
}

/// `#word`, at the start of a word. Not a number: `#1` counts something.
fn tag(rest: &str, before: Option<char>) -> Found {
    if before.is_some_and(|c| !c.is_whitespace() && !"([{,".contains(c)) {
        return None;
    }
    let word = |c: char| c.is_alphanumeric() || "_-/".contains(c);
    let end = rest[1..].find(|c| !word(c)).unwrap_or(rest.len() - 1);
    let name = rest[1..1 + end].trim_end_matches(['-', '/']);
    let named = name.starts_with(|c: char| c.is_alphanumeric() || c == '_') && name.contains(char::is_alphabetic);
    // `#a#b` is neither; the second hash would otherwise be left out of what was meant.
    (named && !rest[1 + end..].starts_with('#')).then(|| (1 + name.len(), Some(Target::Tag(name.to_string()))))
}

/// A bare web address: `https://…`, or `www.…`.
fn address(rest: &str, before: Option<char>) -> Found {
    if before.is_some_and(|c| c.is_ascii_alphanumeric() || "/@.-_".contains(c)) {
        return None;
    }
    let head = ["https://", "http://", "www."]
        .into_iter()
        .find(|h| rest.get(..h.len()).is_some_and(|s| s.eq_ignore_ascii_case(h)))?;
    let mut end = head.len();
    let (mut in_host, mut last) = (true, '.');
    for c in rest[head.len()..].chars() {
        if c.is_whitespace() || c.is_control() || "<>\"`{}|\\^".contains(c) {
            break;
        }
        // A Korean particle on the end of a host is not part of it: "a.com에서".
        if in_host && !c.is_ascii() && last.is_ascii_alphanumeric() {
            break;
        }
        in_host = in_host && !"/?#".contains(c);
        last = c;
        end += c.len_utf8();
    }
    let kept = end_of_address(&rest[..end]);
    let host = rest[head.len()..kept.max(head.len())].split(['/', '?', '#']).next().unwrap_or("");
    let named = host.starts_with(char::is_alphanumeric) || host.starts_with('[');
    (named && (head != "www." || host.contains('.')))
        .then(|| (kept, web(&rest[..kept]).map(Target::Web)))
}

/// Where an address ends once the sentence around it is taken off: `(see https://a.b).`
fn end_of_address(text: &str) -> usize {
    let mut kept = text;
    while let Some(c) = kept.chars().next_back() {
        let open = match c {
            ')' => Some('('),
            ']' => Some('['),
            _ => None,
        };
        let extra = match open {
            Some(open) => kept.matches(c).count() > kept.matches(open).count(),
            None => ".,;:!?'*~…。、」』”’".contains(c),
        };
        if !extra {
            break;
        }
        kept = &kept[..kept.len() - c.len_utf8()];
    }
    kept.len()
}

/// `address` as something to hand to a browser. Nothing but the web: a memo may come from
/// elsewhere, and a link in it must not start a program.
pub fn web(address: &str) -> Option<String> {
    let has = |h: &str| address.get(..h.len()).is_some_and(|s| s.eq_ignore_ascii_case(h));
    if address.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    if has("https://") || has("http://") {
        return Some(address.to_string());
    }
    has("www.").then(|| format!("https://{address}"))
}

/// The tags of a memo, each once however it is capitalised, as first written.
pub fn tags(body: &str, markdown: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if !body.contains('#') {
        return out;
    }
    let mut fences = Fences::new(markdown);
    for line in body.lines() {
        let reading = fences.past(line).filter(|r| *r != Reading::Code && line.contains('#'));
        let Some(reading) = reading else { continue };
        for link in line_links(line, reading == Reading::Markdown) {
            match link.target {
                Target::Tag(name) if !out.iter().any(|t| t.to_lowercase() == name.to_lowercase()) => out.push(name),
                _ => {}
            }
        }
    }
    out
}

/// Every tag of `memos` with how many carry it, the most used first.
pub fn all_tags(memos: &[Memo]) -> Vec<(String, usize)> {
    let mut seen: std::collections::HashMap<String, (String, usize)> = Default::default();
    for memo in memos {
        for tag in tags(&memo.body, memo.markdown) {
            seen.entry(tag.to_lowercase()).or_insert((tag, 0)).1 += 1;
        }
    }
    let mut out: Vec<(String, usize)> = seen.into_values().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    out
}

/// The tag a search asks for: `#word` and nothing else.
pub fn tag_query(query: &str) -> Option<&str> {
    let name = query.trim().strip_prefix('#')?;
    (!name.is_empty() && !name.contains(|c: char| c.is_whitespace() || c == '#')).then_some(name)
}

/// The memos a search for the tag `name` finds: those that carry it, or while it is still
/// being typed and none does, those whose tag begins that way.
pub fn with_tag<'a>(memos: &'a [Memo], name: &str) -> Vec<&'a Memo> {
    let name = name.to_lowercase();
    let holding = |exact: bool| -> Vec<&'a Memo> {
        let fits = |t: &String| {
            let t = t.to_lowercase();
            if exact { t == name } else { t.starts_with(&name) }
        };
        memos.iter().filter(|m| tags(&m.body, m.markdown).iter().any(fits)).collect()
    };
    let exact = holding(true);
    if exact.is_empty() { holding(false) } else { exact }
}

/// What a memo is called in a link, whole: its title, or the first line of its writing.
pub fn link_name(memo: &Memo) -> &str {
    if memo.title.trim().is_empty() || memo.title == derive_title(&memo.body, memo.markdown) {
        title_line(&memo.body, memo.markdown)
    } else {
        memo.title.trim()
    }
}

/// The memo `[[name]]` leads to. Of several called that, the one last written in.
pub fn find_memo<'a>(memos: &'a [Memo], name: &str) -> Option<&'a Memo> {
    let called = |m: &&Memo| same(link_name(m), name) || same(&m.title, name);
    memos.iter().filter(called).max_by_key(|m| m.updated_at)
}

/// What has been typed of a memo link the caret at `at` is still inside of, and where that
/// began: `[[회` with nothing closing it.
pub fn being_linked(body: &str, at: usize) -> Option<(usize, &str)> {
    let line = &body.get(..at)?[body[..at].rfind('\n').map_or(0, |n| n + 1)..];
    let open = line.rfind("[[")?;
    let typed = &line[open + 2..];
    // The caret put into a link that is whole is not typing one.
    let rest = body[at..].lines().next().unwrap_or("");
    let closed = rest.trim_start().starts_with(']')
        || rest.find(['[', ']']).is_some_and(|end| rest[end..].starts_with("]]"));
    (!typed.contains(['[', ']']) && !closed).then_some((at - typed.len() - 2, typed))
}

/// Memos to offer for a link being typed, the ones whose name begins that way first.
pub fn suggest(memos: &[Memo], typed: &str, except: &str, most: usize) -> Vec<String> {
    let want = typed.trim().to_lowercase();
    let mut found: Vec<(bool, i64, &str)> = memos
        .iter()
        .filter(|m| m.id != except)
        .map(|m| (m.updated_at, link_name(m)))
        // A bracket in a name would end the link early.
        .filter(|(_, name)| !name.is_empty() && !name.contains(['[', ']']))
        .filter_map(|(when, name)| {
            let at = name.to_lowercase().find(&want)?;
            Some((at > 0, -when, name))
        })
        .collect();
    found.sort();
    let mut out: Vec<String> = Vec::new();
    for (_, _, name) in found {
        if out.len() < most && !out.iter().any(|o| same(o, name)) {
            out.push(name.to_string());
        }
    }
    out
}

/// Two names said to be the same, whatever their case, spacing and emphasis: a link is written
/// from a heading as it reads.
fn same(a: &str, b: &str) -> bool {
    let words = |s: &str| {
        let plain = s.replace(['*', '`', '~'], "").to_lowercase();
        plain.split_whitespace().map(str::to_string).collect::<Vec<_>>()
    };
    words(a) == words(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, markdown: bool) -> Vec<(&str, Target)> {
        links(text, markdown).into_iter().map(|l| (&text[l.range], l.target)).collect()
    }
    fn webs(text: &str) -> Vec<&str> {
        found(text, false).into_iter().filter(|(_, t)| matches!(t, Target::Web(_))).map(|(s, _)| s).collect()
    }

    #[test]
    fn an_address_ends_where_the_sentence_goes_on() {
        assert_eq!(webs("see https://a.com/b?c=1&d=2."), ["https://a.com/b?c=1&d=2"]);
        assert_eq!(webs("(https://a.com/x_(y))"), ["https://a.com/x_(y)"]);
        assert_eq!(webs("https://a.com에서 봄"), ["https://a.com"]);
        assert_eq!(webs("https://ko.wikipedia.org/wiki/한글, 그리고"), ["https://ko.wikipedia.org/wiki/한글"]);
        assert_eq!(webs("https://한글.kr/a"), ["https://한글.kr/a"]);
        assert_eq!(webs("HTTP://A.com http://localhost:8080/x"), ["HTTP://A.com", "http://localhost:8080/x"]);
        assert_eq!(webs("https:// xhttps://a.com www. www.a"), Vec::<&str>::new());
        assert_eq!(found("www.a.com", false)[0].1, Target::Web("https://www.a.com".into()));
    }

    /// A shared memo must not be able to start a program from a link.
    #[test]
    fn only_the_web_is_opened() {
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "C:\\a.exe", "ms-settings:x", "https://a b"] {
            assert_eq!(web(bad), None, "{bad}");
        }
        assert_eq!(found("[a](file:///x)", true), []);
        assert_eq!(found("[a](https://b.c/#d)", true), [("[a](https://b.c/#d)", Target::Web("https://b.c/#d".into()))]);
    }

    #[test]
    fn a_tag_is_a_word_after_a_hash() {
        let tagged = |s: &str| tags(s, false);
        assert_eq!(tagged("#회의 (#work/a), #a_b-"), ["회의", "work/a", "a_b"]);
        assert_eq!(tagged("#Work #work"), ["Work"]);
        assert_eq!(tagged("#1 a#b # x ## y #a#b https://a.com/#frag"), Vec::<String>::new());
        // Code is not writing, and in markdown neither is anything between backticks.
        assert_eq!(tagged("```c\n#include\n```\n#yes"), ["yes"]);
        assert_eq!(tagged("```\n#in\n`#no`\n```"), ["in"]);
        assert_eq!(tags("```\n#include\n```\n#yes", true), ["yes"]);
    }

    #[test]
    fn a_memo_is_linked_by_its_name() {
        assert_eq!(found("가 [[ 회의록 ]] 나", false), [("[[ 회의록 ]]", Target::Memo("회의록".into()))]);
        assert_eq!(found("[[]] [[a] [[a\n]] [b]", false), []);
        let text = "가 [[회의록]] 나";
        assert_eq!(link_at(text, false, 6), Some(Target::Memo("회의록".into())));
        assert_eq!(link_at(text, false, 1), None);

        let mut a = Memo::new("", "# 회의록\n본문");
        let mut b = Memo::new("회의록", "x");
        (a.markdown, a.updated_at, b.updated_at) = (true, 2, 1);
        let memos = [a, b];
        assert_eq!(find_memo(&memos, "회의록").unwrap().updated_at, 2);
        assert!(find_memo(&memos, "회의").is_none());
        let bold = [Memo::new("프로젝트 **계획**", "")];
        assert!(find_memo(&bold, "프로젝트  계획").is_some() && find_memo(&bold, "**").is_none());
        // A long first line is linked by all of it, or by the title cut from it.
        let long = "가".repeat(60);
        let memos = [Memo::new("가".repeat(40), long.as_str())];
        assert!(find_memo(&memos, &long).is_some() && find_memo(&memos, &"가".repeat(40)).is_some());
    }

    #[test]
    fn a_link_being_typed_is_offered_names() {
        assert_eq!(being_linked("a [[회의", 10), Some((2, "회의")));
        assert_eq!(being_linked("[[a]] b", 7), None);
        assert_eq!(being_linked("[[a]]", 3), None);
        assert_eq!(being_linked("[[a\nb", 5), None);
        assert_eq!(being_linked("[[ab c]] d", 3), None);
        assert_eq!(being_linked("[[a b [[c]]", 3), Some((0, "a")));
        let memos = [Memo::new("주간 회의", ""), Memo::new("회의록", ""), Memo::new("a]b", "")];
        assert_eq!(suggest(&memos, "회의", "", 5), ["회의록", "주간 회의"]);
        assert_eq!(suggest(&memos, "", "", 1).len(), 1);
        assert_eq!(suggest(&memos, "회의록", &memos[1].id, 5), Vec::<String>::new());
    }

    #[test]
    fn a_tag_is_searched_whole_and_by_its_beginning_until_then() {
        let memos = [Memo::new("", "#회의 a"), Memo::new("", "#회의록 b"), Memo::new("", "회의 c")];
        assert_eq!(with_tag(&memos, "회의").len(), 1);
        assert_eq!(with_tag(&memos, "회").len(), 2);
        assert_eq!(tag_query(" #회의 "), Some("회의"));
        assert_eq!((tag_query("#"), tag_query("회의"), tag_query("#a b")), (None, None, None));
        assert_eq!(all_tags(&memos), [("회의".to_string(), 1), ("회의록".to_string(), 1)]);
    }
}
