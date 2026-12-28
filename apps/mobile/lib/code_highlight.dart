/// Colouring the inside of a fenced code block.
///
/// Deliberately not a parser. One scanner, told per language what a comment looks like, what
/// quotes a string and which words are keywords — enough to make code read as code, and it
/// cannot be wrong in a way that loses text: every character comes out in order, in some
/// colour.
///
/// A fence with no language after it (` ``` `) is left alone. Naming one (` ```rust `) is
/// what asks for the colours, as it does in a chat box.
///
/// **Keep in step with the desktop's `highlight.rs`**, which has to colour the same block the
/// same way — the same languages, the same keywords, the same five colours.
library;

import 'package:flutter/material.dart';

/// What a run of code is.
enum CodeKind { plain, keyword, string, number, comment }

/// The colours, chosen against the pale paper a note is written on rather than against an
/// editor's dark background. **Same values as `Kind::color` in `highlight.rs`.**
const Map<CodeKind, Color> codeColors = {
  CodeKind.plain: Color(0xFF24292F),
  CodeKind.keyword: Color(0xFFCF222E),
  CodeKind.string: Color(0xFF0A3069),
  CodeKind.number: Color(0xFF0550AE),
  CodeKind.comment: Color(0xFF6E7781),
};

/// One run of a line and what it is.
class CodeRun {
  const CodeRun(this.length, this.kind);
  final int length;
  final CodeKind kind;
}

/// How one language is written: enough of it to colour, not to understand.
class _Syntax {
  const _Syntax({
    required this.lineComment,
    required this.blockComment,
    required this.quotes,
    this.longQuotes = const [],
    this.rawQuotes = const [],
    required this.keywords,
    this.tags = false,
    this.hashAnywhere = false,
  });
  final List<String> lineComment;
  final List<String>? blockComment; // [open, close]
  final List<String> quotes;

  /// What opens, and closes, a string that can span lines. Looked for before [quotes].
  final List<String> longQuotes;

  /// The ones of those in which a backslash is a character like any other.
  final List<String> rawQuotes;
  final Set<String> keywords;

  /// Markup: the word after a `<` or `</` is the name of a tag, and reads as one. A tag name
  /// is not a word from a fixed list, so this is a rule rather than a keyword set.
  final bool tags;

  /// Whether a `#` starts a comment even in the middle of a word.
  final bool hashAnywhere;
}

const _rustish = {
  'as', 'async', 'await', 'break', 'const', 'continue', 'crate', 'dyn', 'else', 'enum',
  'extern', 'false', 'fn', 'for', 'if', 'impl', 'in', 'let', 'loop', 'match', 'mod', 'move',
  'mut', 'pub', 'ref', 'return', 'self', 'static', 'struct', 'super', 'trait', 'true',
  'type', 'unsafe', 'use', 'where', 'while',
};
const _cish = {
  'auto', 'bool', 'break', 'case', 'catch', 'char', 'class', 'const', 'continue', 'default',
  'delete', 'do', 'double', 'else', 'enum', 'extends', 'extern', 'false', 'final', 'float',
  'for', 'if', 'import', 'int', 'long', 'namespace', 'new', 'null', 'package', 'private',
  'protected', 'public', 'return', 'static', 'struct', 'switch', 'template', 'this', 'throw',
  'true', 'try', 'typedef', 'union', 'unsigned', 'void', 'while',
};
const _javaish = {
  'abstract', 'boolean', 'break', 'byte', 'case', 'catch', 'char', 'class', 'const', 'continue',
  'default', 'do', 'double', 'else', 'enum', 'extends', 'false', 'final', 'finally', 'float',
  'for', 'foreach', 'if', 'implements', 'import', 'in', 'instanceof', 'int', 'interface',
  'internal', 'is', 'long', 'namespace', 'new', 'null', 'out', 'override', 'package', 'private',
  'protected', 'public', 'readonly', 'record', 'return', 'sealed', 'short', 'static', 'string',
  'super', 'switch', 'synchronized', 'this', 'throw', 'throws', 'true', 'try', 'using', 'var',
  'virtual', 'void', 'volatile', 'while', 'yield',
};
const _goish = {
  'any', 'bool', 'break', 'byte', 'case', 'chan', 'const', 'continue', 'default', 'defer',
  'else', 'error', 'fallthrough', 'false', 'float64', 'for', 'func', 'go', 'goto', 'if',
  'import', 'int', 'int64', 'interface', 'iota', 'map', 'nil', 'package', 'range', 'return',
  'rune', 'select', 'string', 'struct', 'switch', 'true', 'type', 'var',
};
const _kotlinish = {
  'as', 'break', 'by', 'catch', 'class', 'companion', 'constructor', 'continue', 'data', 'do',
  'else', 'enum', 'false', 'finally', 'for', 'fun', 'if', 'import', 'in', 'init', 'interface',
  'internal', 'is', 'lateinit', 'null', 'object', 'open', 'override', 'package', 'private',
  'protected', 'public', 'return', 'sealed', 'super', 'suspend', 'this', 'throw', 'true', 'try',
  'typealias', 'val', 'var', 'when', 'while',
};
const _swiftish = {
  'as', 'associatedtype', 'async', 'await', 'break', 'case', 'catch', 'class', 'continue',
  'default', 'defer', 'do', 'else', 'enum', 'extension', 'false', 'fileprivate', 'final', 'for',
  'func', 'guard', 'if', 'import', 'in', 'init', 'inout', 'internal', 'is', 'lazy', 'let',
  'mutating', 'nil', 'override', 'private', 'protocol', 'public', 'repeat', 'return', 'self',
  'Self', 'some', 'static', 'struct', 'subscript', 'super', 'switch', 'throw', 'throws', 'true',
  'try', 'typealias', 'var', 'weak', 'where', 'while',
};
const _jsish = {
  'async', 'await', 'break', 'case', 'catch', 'class', 'const', 'continue', 'default',
  'delete', 'do', 'else', 'export', 'extends', 'false', 'finally', 'for', 'from', 'function',
  'if', 'import', 'in', 'instanceof', 'let', 'new', 'null', 'of', 'return', 'static',
  'super', 'switch', 'this', 'throw', 'true', 'try', 'typeof', 'undefined', 'var', 'void',
  'while', 'yield',
};
const _dartish = {
  'abstract', 'as', 'async', 'await', 'break', 'case', 'catch', 'class', 'const', 'continue',
  'default', 'do', 'else', 'enum', 'export', 'extends', 'extension', 'external', 'factory',
  'false', 'final', 'finally', 'for', 'get', 'if', 'implements', 'import', 'in', 'is',
  'late', 'library', 'mixin', 'new', 'null', 'on', 'part', 'required', 'return', 'set',
  'static', 'super', 'switch', 'this', 'throw', 'true', 'try', 'typedef', 'var', 'void',
  'while', 'with', 'yield',
};
const _pyish = {
  'and', 'as', 'assert', 'async', 'await', 'break', 'class', 'continue', 'def', 'del',
  'elif', 'else', 'except', 'False', 'finally', 'for', 'from', 'global', 'if', 'import',
  'in', 'is', 'lambda', 'None', 'nonlocal', 'not', 'or', 'pass', 'raise', 'return', 'True',
  'try', 'while', 'with', 'yield',
};
const _shish = {
  'case', 'do', 'done', 'elif', 'else', 'esac', 'export', 'fi', 'for', 'function', 'if',
  'in', 'local', 'return', 'then', 'until', 'while',
};
// Both cases: SQL is as often written in capitals as not.
const _sqlish = {
  'and', 'as', 'asc', 'by', 'create', 'delete', 'desc', 'drop', 'from', 'group', 'having',
  'insert', 'into', 'join', 'left', 'limit', 'not', 'null', 'on', 'or', 'order', 'select', 'set',
  'table', 'update', 'values', 'where', 'AND', 'AS', 'ASC', 'BY', 'CREATE', 'DELETE', 'DESC',
  'DROP', 'FROM', 'GROUP', 'HAVING', 'INSERT', 'INTO', 'JOIN', 'LEFT', 'LIMIT', 'NOT', 'NULL',
  'ON', 'OR', 'ORDER', 'SELECT', 'SET', 'TABLE', 'UPDATE', 'VALUES', 'WHERE',
};

/// The language a fence named, or null when it named nothing this build knows.
_Syntax? _syntaxFor(String lang) {
  switch (lang.trim().toLowerCase()) {
    case 'rust':
    case 'rs':
      return const _Syntax(
          lineComment: ['//'], blockComment: ['/*', '*/'], quotes: ['"'], keywords: _rustish);
    case 'c':
    case 'cpp':
    case 'c++':
      return const _Syntax(
          lineComment: ['//'],
          blockComment: ['/*', '*/'],
          quotes: ['"', "'"],
          keywords: _cish);
    case 'java':
      return const _Syntax(
          lineComment: ['//'],
          blockComment: ['/*', '*/'],
          quotes: ['"', "'"],
          longQuotes: ['"""'],
          keywords: _javaish);
    case 'cs':
      return const _Syntax(
          lineComment: ['//'],
          blockComment: ['/*', '*/'],
          quotes: ['"', "'"],
          longQuotes: ['"""'],
          rawQuotes: ['"""'],
          keywords: _javaish);
    case 'go':
      return const _Syntax(
          lineComment: ['//'],
          blockComment: ['/*', '*/'],
          quotes: ['"', "'"],
          longQuotes: ['`'],
          rawQuotes: ['`'],
          keywords: _goish);
    case 'kotlin':
    case 'kt':
      return const _Syntax(
          lineComment: ['//'],
          blockComment: ['/*', '*/'],
          quotes: ['"', "'"],
          longQuotes: ['"""'],
          rawQuotes: ['"""'],
          keywords: _kotlinish);
    case 'swift':
      return const _Syntax(
          lineComment: ['//'],
          blockComment: ['/*', '*/'],
          quotes: ['"'],
          longQuotes: ['"""'],
          keywords: _swiftish);
    case 'js':
    case 'javascript':
    case 'ts':
    case 'typescript':
    case 'jsx':
    case 'tsx':
      return const _Syntax(
          lineComment: ['//'],
          blockComment: ['/*', '*/'],
          quotes: ['"', "'"],
          longQuotes: ['`'],
          keywords: _jsish);
    case 'dart':
      return const _Syntax(
          lineComment: ['//'],
          blockComment: ['/*', '*/'],
          quotes: ['"', "'"],
          longQuotes: ['"""', "'''"],
          keywords: _dartish);
    case 'py':
    case 'python':
      return const _Syntax(
          lineComment: ['#'],
          blockComment: null,
          quotes: ['"', "'"],
          longQuotes: ['"""', "'''"],
          keywords: _pyish,
          hashAnywhere: true);
    case 'sh':
    case 'bash':
    case 'zsh':
    case 'shell':
      return const _Syntax(
          lineComment: ['#'], blockComment: null, quotes: ['"', "'"], keywords: _shish);
    case 'sql':
      return const _Syntax(
          lineComment: ['--'], blockComment: ['/*', '*/'], quotes: ["'"], keywords: _sqlish);
    case 'json':
      return const _Syntax(
          lineComment: [],
          blockComment: null,
          quotes: ['"'],
          keywords: {'false', 'null', 'true'});
    case 'yaml':
    case 'yml':
    case 'ini':
      return const _Syntax(
          lineComment: ['#'],
          blockComment: null,
          quotes: ['"', "'"],
          keywords: {'false', 'true'});
    case 'toml':
      return const _Syntax(
          lineComment: ['#'],
          blockComment: null,
          quotes: ['"', "'"],
          longQuotes: ['"""', "'''"],
          rawQuotes: ["'''"],
          keywords: {'false', 'true'});
    // Markup: the tag names carry the meaning, and there is no list of them to check
    // against — anything after a `<` is one.
    case 'html':
    case 'xml':
    case 'svg':
    case 'xhtml':
      return const _Syntax(
          lineComment: [],
          blockComment: ['<!--', '-->'],
          quotes: ['"', "'"],
          keywords: {},
          tags: true);
    case 'css':
      return const _Syntax(
          lineComment: [], blockComment: ['/*', '*/'], quotes: ['"', "'"], keywords: {});
    case 'scss':
      return const _Syntax(
          lineComment: ['//'],
          blockComment: ['/*', '*/'],
          quotes: ['"', "'"],
          keywords: {});
    default:
      return null;
  }
}

/// Whether a fence tag names a language this can colour.
bool knownLanguage(String lang) => _syntaxFor(lang) != null;

/// Carries a block comment or a long string from one line to the next.
class CodeScanner {
  CodeScanner(String lang) : _syntax = _syntaxFor(lang);
  final _Syntax? _syntax;

  /// What the last line ended inside of: what closes it, and which it is.
  (String, CodeKind)? _open;

  /// Whether this scanner colours anything at all.
  bool get colours => _syntax != null;

  /// The runs of one line, left to right. Their lengths add up to `line.length` exactly.
  List<CodeRun> scan(String line) {
    final syntax = _syntax;
    if (syntax == null) return [CodeRun(line.length, CodeKind.plain)];

    final runs = <CodeRun>[];
    var i = 0;
    var plainFrom = 0;

    void flush(int to) {
      if (to > plainFrom) runs.add(CodeRun(to - plainFrom, CodeKind.plain));
      plainFrom = to;
    }

    // Matched in place: a copy of the rest at every letter made one long line take seconds.
    while (i < line.length) {
      var from = i;
      var inside = _open;
      if (inside == null) {
        final block = syntax.blockComment;
        if (block != null && line.startsWith(block[0], i)) {
          inside = (block[1], CodeKind.comment);
          from += block[0].length;
        } else {
          for (final quote in syntax.longQuotes) {
            if (!line.startsWith(quote, i)) continue;
            inside = (quote, CodeKind.string);
            from += quote.length;
            break;
          }
        }
      }
      if (inside != null) {
        flush(i);
        final (close, kind) = inside;
        final at = _closesAt(line, from, close,
            escapes: kind == CodeKind.string && !syntax.rawQuotes.contains(close));
        final end = at < 0 ? line.length : at + close.length;
        runs.add(CodeRun(end - i, kind));
        _open = at < 0 ? inside : null;
        i = end;
        plainFrom = i;
        continue;
      }

      // Only Python reads a `#` inside a word as the start of a comment.
      bool starts(String p) =>
          line.startsWith(p, i) && (p != '#' || syntax.hashAnywhere || !_joinedToAWord(line, i));
      if (syntax.lineComment.any(starts)) {
        flush(i);
        runs.add(CodeRun(line.length - i, CodeKind.comment));
        return runs;
      }

      final ch = line[i];
      if (syntax.quotes.contains(ch)) {
        flush(i);
        final end = _stringEnd(line, i, ch);
        runs.add(CodeRun(end - i, CodeKind.string));
        i = end;
        plainFrom = i;
        continue;
      }

      if (_isDigit(ch) && !_insideWord(line, i)) {
        flush(i);
        final end = _wordEnd(line, i, (c) => c.codeUnitAt(0) < 0x80 && _isWordChar(c) || c == '.');
        runs.add(CodeRun(end - i, CodeKind.number));
        i = end;
        plainFrom = i;
        continue;
      }

      // Markup: `<tag`, `</tag`. The name is whatever follows, not a word from a list.
      if (syntax.tags && ch == '<') {
        final after = i + 1 + (line.startsWith('</', i) ? 1 : 0);
        final end = _wordEnd(line, after, (c) => _isLetter(c) || _isDigit(c) || c == '-' || c == ':');
        if (end > after) {
          flush(i);
          runs.add(CodeRun(end - i, CodeKind.keyword));
          i = end;
          plainFrom = i;
          continue;
        }
      }

      if (_isLetter(ch) || ch == '_') {
        final end = _wordEnd(line, i, _isWordChar);
        if (syntax.keywords.contains(line.substring(i, end))) {
          flush(i);
          runs.add(CodeRun(end - i, CodeKind.keyword));
          plainFrom = end;
        }
        i = end;
        continue;
      }

      i += 1;
    }
    flush(line.length);
    return runs;
  }
}

/// Where [close] is in [line] from [start] on, or -1; in a string, not counting one behind a
/// backslash.
int _closesAt(String line, int start, String close, {required bool escapes}) {
  if (!escapes) return line.indexOf(close, start);
  for (var i = start; i < line.length; i++) {
    if (line.startsWith(close, i)) return i;
    if (line[i] == r'\') i++;
  }
  return -1;
}

/// Where the string opened at `start` ends, past its closing quote; the end of the line when
/// it never closes, which is what an unfinished string looks like while it is being typed.
int _stringEnd(String line, int start, String quote) {
  var i = start + 1;
  while (i < line.length) {
    if (line[i] == r'\') {
      i += 2;
      continue;
    }
    if (line[i] == quote) return i + 1;
    i += 1;
  }
  return line.length;
}

/// Whether there is something other than a space or `;` right before [at].
bool _joinedToAWord(String line, int at) =>
    at > 0 && line[at - 1] != ';' && line[at - 1].trim().isNotEmpty;

int _wordEnd(String line, int start, bool Function(String) keep) {
  var i = start;
  while (i < line.length && keep(line[i])) {
    i += 1;
  }
  return i;
}

bool _isDigit(String c) => c.codeUnitAt(0) >= 0x30 && c.codeUnitAt(0) <= 0x39;

bool _isLetter(String c) {
  final u = c.codeUnitAt(0);
  return (u >= 0x41 && u <= 0x5A) || (u >= 0x61 && u <= 0x7A) || (u > 0x7F && _letter.hasMatch(c));
}

/// A letter past ASCII. Not everything there is: a web page's own spaces, arrows and quotes
/// come along in what is copied from it.
final RegExp _letter = RegExp(r'[\p{L}\p{N}]', unicode: true);

bool _isWordChar(String c) => _isLetter(c) || _isDigit(c) || c == '_';

/// Whether the character at `at` continues a word, so `utf8` is not read as the number 8.
bool _insideWord(String line, int at) => at > 0 && _isWordChar(line[at - 1]);
