//! Colouring the inside of a fenced code block.
//!
//! Deliberately not a parser. One scanner, told per language what a comment looks like, what
//! quotes a string and which words are keywords — that is enough to make code read as code,
//! and it cannot be wrong in a way that loses text: every character of the block comes out in
//! order, in some colour.
//!
//! A fence with no language after it (` ``` `) is left alone, the way it was before this
//! existed. Naming one (` ```rust `) is what asks for the colours, as it does in a chat box.
//!
//! **Keep in step with the phone's `code_highlight.dart`**, which has to colour the same
//! block the same way.

use crate::{CodeLine, CodeToken};
use slint::{Color, ModelRc, SharedString, VecModel};

/// What a run of code is. The colours are one set for both platforms, chosen against the pale
/// paper a note is written on rather than against an editor's dark background.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Plain,
    Keyword,
    String,
    Number,
    Comment,
}

impl Kind {
    fn color(self) -> Color {
        match self {
            Kind::Plain => Color::from_rgb_u8(0x24, 0x29, 0x2f),
            Kind::Keyword => Color::from_rgb_u8(0xcf, 0x22, 0x2e),
            Kind::String => Color::from_rgb_u8(0x0a, 0x30, 0x69),
            Kind::Number => Color::from_rgb_u8(0x05, 0x50, 0xae),
            Kind::Comment => Color::from_rgb_u8(0x6e, 0x77, 0x81),
        }
    }
}

/// How one language is written: enough of it to colour, not to understand.
struct Syntax {
    /// Everything after this on a line is a comment.
    line_comment: &'static [&'static str],
    /// Opening and closing of a comment that can span lines; empty when the language has none.
    block_comment: Option<(&'static str, &'static str)>,
    /// Characters that open and close a string.
    quotes: &'static [char],
    /// What opens, and closes, a string that can span lines. Looked for before `quotes`.
    long_quotes: &'static [&'static str],
    /// The ones of those in which a backslash is a character like any other.
    raw_quotes: &'static [&'static str],
    keywords: &'static [&'static str],
    /// Markup: the word after a `<` or `</` is the name of a tag, and reads as one. A tag
    /// name is not a word from a fixed list, so this is a rule rather than a keyword set.
    tags: bool,
    /// Whether a `#` starts a comment even in the middle of a word.
    hash_anywhere: bool,
}

const RUSTISH: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "pub", "ref", "return", "self", "static", "struct", "super", "trait", "true",
    "type", "unsafe", "use", "where", "while",
];
const CISH: &[&str] = &[
    "auto", "bool", "break", "case", "catch", "char", "class", "const", "continue", "default",
    "delete", "do", "double", "else", "enum", "extends", "extern", "false", "final", "float",
    "for", "if", "import", "int", "long", "namespace", "new", "null", "package", "private",
    "protected", "public", "return", "static", "struct", "switch", "template", "this", "throw",
    "true", "try", "typedef", "union", "unsigned", "void", "while",
];
const JAVAISH: &[&str] = &[
    "abstract", "boolean", "break", "byte", "case", "catch", "char", "class", "const",
    "continue", "default", "do", "double", "else", "enum", "extends", "false", "final",
    "finally", "float", "for", "foreach", "if", "implements", "import", "in", "instanceof",
    "int", "interface", "internal", "is", "long", "namespace", "new", "null", "out", "override",
    "package", "private", "protected", "public", "readonly", "record", "return", "sealed",
    "short", "static", "string", "super", "switch", "synchronized", "this", "throw", "throws",
    "true", "try", "using", "var", "virtual", "void", "volatile", "while", "yield",
];
const GOISH: &[&str] = &[
    "any", "bool", "break", "byte", "case", "chan", "const", "continue", "default", "defer",
    "else", "error", "fallthrough", "false", "float64", "for", "func", "go", "goto", "if",
    "import", "int", "int64", "interface", "iota", "map", "nil", "package", "range", "return",
    "rune", "select", "string", "struct", "switch", "true", "type", "var",
];
const KOTLINISH: &[&str] = &[
    "as", "break", "by", "catch", "class", "companion", "constructor", "continue", "data", "do",
    "else", "enum", "false", "finally", "for", "fun", "if", "import", "in", "init", "interface",
    "internal", "is", "lateinit", "null", "object", "open", "override", "package", "private",
    "protected", "public", "return", "sealed", "super", "suspend", "this", "throw", "true",
    "try", "typealias", "val", "var", "when", "while",
];
const SWIFTISH: &[&str] = &[
    "as", "associatedtype", "async", "await", "break", "case", "catch", "class", "continue",
    "default", "defer", "do", "else", "enum", "extension", "false", "fileprivate", "final",
    "for", "func", "guard", "if", "import", "in", "init", "inout", "internal", "is", "lazy",
    "let", "mutating", "nil", "override", "private", "protocol", "public", "repeat", "return",
    "self", "Self", "some", "static", "struct", "subscript", "super", "switch", "throw",
    "throws", "true", "try", "typealias", "var", "weak", "where", "while",
];
const JSISH: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "default",
    "delete", "do", "else", "export", "extends", "false", "finally", "for", "from", "function",
    "if", "import", "in", "instanceof", "let", "new", "null", "of", "return", "static",
    "super", "switch", "this", "throw", "true", "try", "typeof", "undefined", "var", "void",
    "while", "yield",
];
const DARTISH: &[&str] = &[
    "abstract", "as", "async", "await", "break", "case", "catch", "class", "const", "continue",
    "default", "do", "else", "enum", "export", "extends", "extension", "external", "factory",
    "false", "final", "finally", "for", "get", "if", "implements", "import", "in", "is",
    "late", "library", "mixin", "new", "null", "on", "part", "required", "return", "set",
    "static", "super", "switch", "this", "throw", "true", "try", "typedef", "var", "void",
    "while", "with", "yield",
];
const PYISH: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
    "elif", "else", "except", "False", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True",
    "try", "while", "with", "yield",
];
const SHISH: &[&str] = &[
    "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if",
    "in", "local", "return", "then", "until", "while",
];
// Both cases: SQL is as often written in capitals as not.
const SQLISH: &[&str] = &[
    "and", "as", "asc", "by", "create", "delete", "desc", "drop", "from", "group", "having",
    "insert", "into", "join", "left", "limit", "not", "null", "on", "or", "order", "select",
    "set", "table", "update", "values", "where", "AND", "AS", "ASC", "BY", "CREATE", "DELETE",
    "DESC", "DROP", "FROM", "GROUP", "HAVING", "INSERT", "INTO", "JOIN", "LEFT", "LIMIT", "NOT",
    "NULL", "ON", "OR", "ORDER", "SELECT", "SET", "TABLE", "UPDATE", "VALUES", "WHERE",
];

/// The five things one arm of [`syntax`] answers, in the order [`Syntax`] takes them.
type Rules = (
    &'static [&'static str],
    Option<(&'static str, &'static str)>,
    &'static [char],
    &'static [&'static str],
    bool,
);

/// The language a fence named, or `None` when it named nothing this build knows.
///
/// Unknown is not an error: the block is drawn plainly, which is what a fence did before any
/// of this and what a name nobody recognises should do.
fn syntax(lang: &str) -> Option<Syntax> {
    let (line_comment, block_comment, quotes, keywords, tags): Rules =
        match lang.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => (&["//"], Some(("/*", "*/")), &['"'], RUSTISH, false),
        "c" | "cpp" | "c++" => (&["//"], Some(("/*", "*/")), &['"', '\''], CISH, false),
        "java" | "cs" => (&["//"], Some(("/*", "*/")), &['"', '\''], JAVAISH, false),
        "go" => (&["//"], Some(("/*", "*/")), &['"', '\''], GOISH, false),
        "kotlin" | "kt" => (&["//"], Some(("/*", "*/")), &['"', '\''], KOTLINISH, false),
        "swift" => (&["//"], Some(("/*", "*/")), &['"'], SWIFTISH, false),
        "js" | "javascript" | "ts" | "typescript" | "jsx" | "tsx" => {
            (&["//"], Some(("/*", "*/")), &['"', '\''], JSISH, false)
        }
        "dart" => (&["//"], Some(("/*", "*/")), &['"', '\''], DARTISH, false),
        "py" | "python" => (&["#"], None, &['"', '\''], PYISH, false),
        "sh" | "bash" | "zsh" | "shell" => (&["#"], None, &['"', '\''], SHISH, false),
        "sql" => (&["--"], Some(("/*", "*/")), &['\''], SQLISH, false),
        "json" => (&[], None, &['"'], &["false", "null", "true"], false),
        "yaml" | "yml" | "toml" | "ini" => (&["#"], None, &['"', '\''], &["false", "true"], false),
        // Markup: the tag names carry the meaning, and there is no list of them to check
        // against — anything after a `<` is one.
        "html" | "xml" | "svg" | "xhtml" => {
            (&[], Some(("<!--", "-->")), &['"', '\''], &[], true)
        }
        "css" => (&[], Some(("/*", "*/")), &['"', '\''], &[], false),
        "scss" => (&["//"], Some(("/*", "*/")), &['"', '\''], &[], false),
        _ => return None,
    };
    let hash_anywhere = matches!(lang.trim().to_ascii_lowercase().as_str(), "py" | "python");
    let long_quotes: &[&str] = match lang.trim().to_ascii_lowercase().as_str() {
        "js" | "javascript" | "ts" | "typescript" | "jsx" | "tsx" | "go" => &["`"],
        "py" | "python" | "dart" | "toml" => &["\"\"\"", "'''"],
        "java" | "cs" | "kotlin" | "kt" | "swift" => &["\"\"\""],
        _ => &[],
    };
    let raw_quotes: &[&str] = match lang.trim().to_ascii_lowercase().as_str() {
        "go" => &["`"],
        "cs" | "kotlin" | "kt" => &["\"\"\""],
        "toml" => &["'''"],
        _ => &[],
    };
    Some(Syntax { line_comment, block_comment, quotes, long_quotes, raw_quotes, keywords, tags, hash_anywhere })
}

/// Splits code into coloured lines. `lang` is whatever followed the opening fence.
///
/// Every character comes back exactly once and in order, whatever the language does — the
/// worst an unknown construct can cost is a run in the wrong colour.
pub(crate) fn lines(code: &str, lang: &str) -> Vec<CodeLine> {
    let Some(syntax) = syntax(lang) else {
        return Vec::new();
    };
    let mut open = None;
    code.lines()
        .map(|line| {
            let mut runs = scan(line, &syntax, &mut open);
            // A line with no text in it is drawn no height at all, and blank lines went missing.
            if runs.is_empty() {
                runs.push((" ", Kind::Plain));
            }
            CodeLine {
                tokens: ModelRc::new(VecModel::from(
                    runs.into_iter()
                        .map(|(text, kind)| CodeToken {
                            text: SharedString::from(crate::hangul::for_slint(text)),
                            color: kind.color(),
                        })
                        .collect::<Vec<_>>(),
                )),
            }
        })
        .collect()
}

/// What a line ended inside of, a block comment or a long string: what closes it, and which.
type Open = Option<(&'static str, Kind)>;

/// One line, as runs of text and what each run is. `open` carries a block comment or a long
/// string across lines and is updated.
fn scan<'a>(line: &'a str, syntax: &Syntax, open: &mut Open) -> Vec<(&'a str, Kind)> {
    let mut out: Vec<(&str, Kind)> = Vec::new();
    let mut i = 0;
    let mut plain_from = 0;

    // Closes the run of ordinary characters gathered so far.
    fn flush<'a>(out: &mut Vec<(&'a str, Kind)>, line: &'a str, from: usize, to: usize) {
        if to > from {
            out.push((&line[from..to], Kind::Plain));
        }
    }

    while i < line.len() {
        if !line.is_char_boundary(i) {
            i += 1;
            continue;
        }
        let rest = &line[i..];

        let long = syntax.long_quotes.iter().map(|q| (*q, *q, Kind::String));
        let starting = syntax.block_comment.map(|(a, b)| (a, b, Kind::Comment)).into_iter().chain(long);
        let started = match *open {
            Some((close, kind)) => Some((0, close, kind)),
            None => {
                let mut starting = starting.filter(|(opens, ..)| rest.starts_with(opens));
                starting.next().map(|(opens, close, kind)| (opens.len(), close, kind))
            }
        };
        if let Some((from, close, kind)) = started {
            flush(&mut out, line, plain_from, i);
            let closed = closes_at(&rest[from..], close, kind == Kind::String && !syntax.raw_quotes.contains(&close));
            let end = closed.map_or(line.len(), |at| i + from + at + close.len());
            out.push((&line[i..end], kind));
            *open = closed.is_none().then_some((close, kind));
            i = end;
            plain_from = i;
            continue;
        }

        // Only Python reads a `#` inside a word as the start of a comment.
        let starts = |p: &str| p != "#" || syntax.hash_anywhere || !joined_to_a_word(line, i);
        if syntax.line_comment.iter().any(|p| rest.starts_with(p) && starts(p)) {
            flush(&mut out, line, plain_from, i);
            out.push((rest, Kind::Comment));
            return out;
        }

        let ch = rest.chars().next().expect("i is on a boundary inside the line");
        if syntax.quotes.contains(&ch) {
            flush(&mut out, line, plain_from, i);
            let end = string_end(line, i, ch);
            out.push((&line[i..end], Kind::String));
            i = end;
            plain_from = i;
            continue;
        }

        if ch.is_ascii_digit() && !starts_inside_word(line, i) {
            flush(&mut out, line, plain_from, i);
            let end = word_end(line, i, |c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
            out.push((&line[i..end], Kind::Number));
            i = end;
            plain_from = i;
            continue;
        }

        // Markup: `<tag`, `</tag`. The name is whatever follows, not a word from a list.
        if syntax.tags && ch == '<' {
            let after = i + 1 + usize::from(rest[1..].starts_with('/'));
            let end = word_end(line, after, |c| c.is_alphanumeric() || c == '-' || c == ':');
            if end > after {
                flush(&mut out, line, plain_from, i);
                out.push((&line[i..end], Kind::Keyword));
                i = end;
                plain_from = i;
                continue;
            }
        }

        if ch.is_alphabetic() || ch == '_' {
            let end = word_end(line, i, |c| c.is_alphanumeric() || c == '_');
            let word = &line[i..end];
            if syntax.keywords.contains(&word) {
                flush(&mut out, line, plain_from, i);
                out.push((word, Kind::Keyword));
                plain_from = end;
            }
            i = end;
            continue;
        }

        i += ch.len_utf8();
    }
    flush(&mut out, line, plain_from, line.len());
    out
}

/// Where `close` is in `text`; in a string, not counting one behind a backslash.
fn closes_at(text: &str, close: &str, escapes: bool) -> Option<usize> {
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if text[at..].starts_with(close) {
            return Some(at);
        }
        if escapes && c == '\\' {
            chars.next();
        }
    }
    None
}

/// Where the string opened at `start` ends, past its closing quote; the end of the line when
/// it never closes, which is what an unfinished string looks like while it is being typed.
fn string_end(line: &str, start: usize, quote: char) -> usize {
    let mut chars = line[start + quote.len_utf8()..].char_indices();
    while let Some((offset, c)) = chars.next() {
        if c == '\\' {
            chars.next();
            continue;
        }
        if c == quote {
            return start + quote.len_utf8() + offset + c.len_utf8();
        }
    }
    line.len()
}

/// Where the run of characters matching `keep` starting at `start` ends.
fn word_end(line: &str, start: usize, keep: impl Fn(char) -> bool) -> usize {
    line[start..]
        .char_indices()
        .find(|(_, c)| !keep(*c))
        .map(|(offset, _)| start + offset)
        .unwrap_or(line.len())
}

/// Whether there is something other than a space or `;` right before `at`.
fn joined_to_a_word(line: &str, at: usize) -> bool {
    line[..at].chars().next_back().is_some_and(|c| !c.is_whitespace() && c != ';')
}

/// Whether the character at `at` continues a word, so `utf8` is not read as the number 8.
fn starts_inside_word(line: &str, at: usize) -> bool {
    line[..at]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runs of one line, as (text, kind).
    fn runs<'a>(line: &'a str, lang: &str) -> Vec<(&'a str, Kind)> {
        let syntax = syntax(lang).expect("a language this build knows");
        scan(line, &syntax, &mut None)
    }

    #[test]
    fn a_blank_line_keeps_its_place() {
        let drawn = lines("a\n\n\nb", "rust");
        assert_eq!(drawn.len(), 4);
        assert!(drawn.iter().all(|l| slint::Model::row_count(&l.tokens) > 0));
    }

    /// Whatever the language, the block comes back whole: this is code someone wrote, and a
    /// scanner that drops a character of it is worse than no colour at all.
    #[test]
    fn every_character_survives() {
        for (line, lang) in [
            ("fn main() { let x = 1; }", "rust"),
            ("// just a comment", "rust"),
            ("let s = \"a \\\" b\"; // after", "rust"),
            ("/* open", "rust"),
            ("x = 'unterminated", "python"),
            ("가나다 = \"한글\"  # 주석", "python"),
            ("SELECT * FROM t WHERE a = 'b'", "sql"),
            ("", "rust"),
            ("utf8 and 3.14 and x2", "rust"),
        ] {
            let joined: String = runs(line, lang).iter().map(|(t, _)| *t).collect();
            assert_eq!(joined, line, "for {line:?}");
        }
    }

    #[test]
    fn keywords_strings_numbers_and_comments_are_told_apart() {
        let got = runs("let x = 42; // note", "rust");
        assert!(got.contains(&("let", Kind::Keyword)));
        assert!(got.contains(&("42", Kind::Number)));
        assert!(got.contains(&("// note", Kind::Comment)));
        assert!(runs("s = \"hi\"", "python").contains(&("\"hi\"", Kind::String)));
    }

    /// A `#` inside a word is a letter of it, and plain CSS has no `//`: an address in either
    /// was greyed out from there to the end of the line. Same cases as the phone's test.
    #[test]
    fn an_address_does_not_start_a_comment() {
        let comments = |line: &str, lang: &str| -> Vec<String> {
            let of = runs(line, lang).into_iter().filter(|(_, k)| *k == Kind::Comment);
            of.map(|(t, _)| t.to_string()).collect()
        };
        assert!(comments("url: http://a.b/#top", "yaml").is_empty());
        assert!(comments("echo ${#list[@]} $#", "sh").is_empty());
        assert!(comments("a { background: url(http://a.b/c.png); }", "css").is_empty());
        assert_eq!(comments("ls # all", "sh"), ["# all"]);
        assert_eq!(comments("x = 1# one", "python"), ["# one"]);
        assert_eq!(comments("$a: 1; // one", "scss"), ["// one"]);
    }

    /// A word that merely contains a keyword is not one, and a digit inside a name is not a
    /// number.
    #[test]
    fn only_whole_words_count() {
        assert!(!runs("letter = 1", "rust").contains(&("let", Kind::Keyword)));
        assert!(!runs("utf8 = 1", "rust").contains(&("8", Kind::Number)));
    }

    /// A block comment that opens on one line goes on until it closes.
    #[test]
    fn a_block_comment_runs_past_the_end_of_a_line() {
        let syntax = syntax("rust").unwrap();
        let mut open = None;
        let first = scan("code /* start", &syntax, &mut open);
        assert!(open.is_some(), "the comment is still open");
        assert!(first.contains(&("/* start", Kind::Comment)));
        let second = scan("still comment */ code", &syntax, &mut open);
        assert!(open.is_none(), "and closes on the next line");
        assert!(second.contains(&("still comment */", Kind::Comment)));
    }

    /// From its second line on, a long string was read as code. Same cases as the phone's test.
    #[test]
    fn a_long_string_runs_past_the_end_of_a_line() {
        let strings = |code: &str, lang: &str| -> Vec<String> {
            let (syntax, mut open) = (syntax(lang).unwrap(), None);
            let runs = code.lines().flat_map(|l| scan(l, &syntax, &mut open)).collect::<Vec<_>>();
            assert_eq!(runs.iter().map(|r| r.0).collect::<String>(), code.replace('\n', ""));
            runs.into_iter().filter(|r| r.1 == Kind::String).map(|r| r.0.to_string()).collect()
        };
        assert_eq!(strings("x = \"\"\"for\nif it's\"\"\" + 'a'", "python"), ["\"\"\"for", "if it's\"\"\"", "'a'"]);
        assert_eq!(strings("f(`a \\` b\nreturn`)", "js"), ["`a \\` b", "return`"]);
        assert_eq!(strings("a = ''\nif b", "python"), ["''"]);
        assert_eq!(strings("`한글\n끝`; `x`", "go"), ["`한글", "끝`", "`x`"]);
        // A backslash escapes nothing in these, so it does not keep the string open.
        assert_eq!(strings("a := `C:\\`\nreturn a", "go"), ["`C:\\`"]);
        assert_eq!(strings("val a = \"\"\"\\\"\"\"\nval b", "kt"), ["\"\"\"\\\"\"\""]);
    }

    /// Go, Kotlin and Swift were read with C's words, which do not have the ones they start
    /// a line with.
    #[test]
    fn each_language_has_its_own_words() {
        for (line, lang, words) in [
            ("func main() { var x int }", "go", vec!["func", "var", "int"]),
            ("fun main() { val x = when (y) {} }", "kt", vec!["fun", "val", "when"]),
            ("guard let x = y else { return nil }", "swift", vec!["guard", "let", "else", "return", "nil"]),
            ("public interface A { boolean b(); }", "java", vec!["public", "interface", "boolean"]),
        ] {
            let got: Vec<_> = runs(line, lang).into_iter().filter(|r| r.1 == Kind::Keyword).map(|r| r.0).collect();
            assert_eq!(got, words, "{lang}");
        }
    }

    /// Markup has no keyword list: what reads as a tag is whatever follows a `<`.
    #[test]
    fn markup_colours_its_tags_and_attributes() {
        let got = runs("<b class=\"x\">hi</b>", "html");
        assert!(got.contains(&("<b", Kind::Keyword)));
        assert!(got.contains(&("</b", Kind::Keyword)));
        assert!(got.contains(&("\"x\"", Kind::String)));
        // And nothing is lost on the way.
        let joined: String = got.iter().map(|(t, _)| *t).collect();
        assert_eq!(joined, "<b class=\"x\">hi</b>");
    }

    /// A fence with no language, or one nobody here knows, is left plain.
    #[test]
    fn an_unknown_language_is_not_coloured() {
        assert!(syntax("").is_none());
        assert!(syntax("brainfuck").is_none());
        assert!(lines("anything", "").is_empty());
        // The tag is taken as written apart from case and space around it.
        assert!(syntax("rust").is_some());
        assert!(syntax("Python").is_some());
        assert!(syntax("  sh  ").is_some());
    }
}
