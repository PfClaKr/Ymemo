/// Markdown, styled where it is typed.
///
/// A memo is plain writing with marked-off regions in it, the way a chat message is:
///
/// - ordinary lines are **plain text**. `**stars**` typed in a shopping list are stars.
/// - a bare ` ``` ` fence opens a **markdown region**: inside it the marks mean what they say.
/// - ` ```rust ` and friends open a **code block**, coloured by `code_highlight.dart`.
///
/// Marking the formatting off is the point: nobody has to escape anything, and a memo that
/// was never meant to be markdown cannot be reformatted behind the user's back. A memo can
/// also be switched to markdown as a whole, and then every fence in it is code.
///
/// The memo keeps its markers: `**like this**` is stored exactly as written, and what
/// changes is only how it is drawn. That is the whole reason this is a `TextEditingController`
/// and not a rich-text editor — every character the field shows is a character in the memo,
/// so the caret, the selection, undo and the Rust side all keep working on plain text, and a
/// memo written on the phone is the same string the desktop sticky opens.
///
/// The markers stay visible but faded, the way a chat box does it: seeing `**` tells you why
/// the words went bold and how to take it back, and hiding them would move the caret out of
/// step with the text underneath.
///
/// **Keep in step with the desktop's `markdown.rs`**, which recognises the same subset for
/// the sticky's read view.
library;

import 'dart:math' as math;

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/material.dart';

import 'code_highlight.dart';
import 'links.dart';

/// One run of the text and how it is drawn.
class _Run {
  _Run(this.start, this.end, this.style);
  final int start;
  final int end;
  final TextStyle style;
}

/// How much bigger a heading is than the body, by level (1..6).
const List<double> _headingScale = [1.45, 1.30, 1.18, 1.10, 1.05, 1.0];

/// What a fence line names, "" for a bare one; null when it is no fence. With backticks
/// further on it is code on its own line, "```npm i```": read as a fence it made code of all
/// that followed. **Same rule as `fence_tag` in `markdown.rs`.**
String? fenceTag(String line) {
  final left = line.trimLeft();
  if (!left.startsWith('```')) return null;
  final tag = left.replaceFirst(RegExp('^`+'), '').trim();
  return tag.contains('`') ? null : tag;
}

/// How a line of a memo is read.
enum Reading { plain, markdown, code }

/// The fences of a memo, walked a line at a time. **As `Fences` in the core's `title.rs`.**
class Fences {
  Fences(this.markdown);

  /// The whole memo is markdown, and then every fence is code.
  final bool markdown;
  Reading? _open;

  /// Goes past [line] and says how it is read; null for a fence line itself.
  Reading? past(String line) {
    final tag = fenceTag(line);
    if (tag == null) return _open ?? (markdown ? Reading.markdown : Reading.plain);
    final inside = tag.isEmpty && !markdown ? Reading.markdown : Reading.code;
    _open = _open == null ? inside : null;
    return null;
  }

  /// Whether the line after the last one is code.
  bool get inCode => _open == Reading.code;
}

final RegExp _quoteMark = RegExp(r'^\s*> ?');
final RegExp _rule = RegExp(r'^\s*([-*_])(?: *\1){2,} *\s*$');

/// `---`, `***` or `___`: a line across the note.
bool isRule(String line) => _rule.hasMatch(line);

/// How many letters of [line] are the marks of the quotes it is in; 0 outside of any.
int _quoted(String line) {
  var at = 0;
  for (var depth = 0; depth < 6; depth++) {
    final m = _quoteMark.firstMatch(line.substring(at));
    if (m == null) break;
    at += m.end;
  }
  return at;
}

/// Splits `text` into styled runs. Every character of `text` appears exactly once, in order,
/// so the result can back an editable field.
///
/// With [blockBackground] off, a fenced block's lines are drawn without a background of their
/// own and the caller paints one behind the whole block ([CodeBlockPainter]): a background on
/// the text stops where each line's letters stop, so a block came out as a ragged stack of
/// bars one line long each. Inline `code` keeps its own either way.
List<TextSpan> markdownSpans(
  String text, {
  required TextStyle base,
  required Color marker,
  required Color codeBackground,
  bool blockBackground = true,
  bool markdown = false,
}) {
  final runs = <_Run>[];
  final inline = base.copyWith(fontFamily: 'monospace', backgroundColor: codeBackground);
  final mono = blockBackground ? inline : base.copyWith(fontFamily: 'monospace');
  final markerStyle = base.copyWith(color: marker);

  var offset = 0;
  final fences = Fences(markdown);
  // The scanner for the block being typed, made when a fence names a language and thrown
  // away when it closes. Null means the block is drawn plainly, which is what an unnamed
  // fence has always done.
  CodeScanner? scanner;
  final lines = _lines(text);
  for (var i = 0; i < lines.length; i++) {
    final line = lines[i];
    final end = offset + line.length;
    final reading = fences.past(line);
    // The newline between two lines is a character of the memo like any other, and the runs
    // have to account for it or every multi-line note falls back to plain text.
    void endLine(TextStyle style) {
      if (i < lines.length - 1) runs.add(_Run(end, end + 1, style));
      offset = end + 1;
    }

    // A fence line toggles the block. The line itself is drawn as code, so an unclosed
    // fence looks unfinished rather than looking like ordinary writing.
    if (reading == null) {
      final tag = fences.inCode ? fenceTag(line)! : '';
      scanner = tag.isEmpty ? null : CodeScanner(tag);
      runs.add(_Run(offset, end, mono.copyWith(color: marker)));
      endLine(mono);
      continue;
    }
    if (reading == Reading.code) {
      final colouring = scanner;
      if (colouring != null && colouring.colours) {
        var at = offset;
        for (final run in colouring.scan(line)) {
          runs.add(_Run(at, at + run.length, mono.copyWith(color: codeColors[run.kind])));
          at += run.length;
        }
      } else {
        runs.add(_Run(offset, end, mono));
      }
      endLine(mono);
      continue;
    }
    final inMarkdown = reading == Reading.markdown;
    final drawn = inMarkdown
        ? _markdownLine(line, offset, base, markerStyle, inline)
        // Outside a region the writing is writing: no marks are read, nothing is restyled.
        : [_Run(offset, end, base)];
    runs.addAll(_withLinks(drawn, line, offset, marker.withValues(alpha: 1), inMarkdown));
    endLine(base);
  }

  final spans = [
    for (final run in runs)
      TextSpan(text: text.substring(run.start, run.end), style: run.style),
  ];
  // The runs must put the string back together exactly, in order and once each: they back an
  // editable field, so a gap or an overlap would move the caret away from the letter it is
  // standing on. Rather than trust the arithmetic, check it — and if it ever fails, draw the
  // memo as plain text. Losing the styling is a blemish; losing the caret is not usable.
  if (spans.map((s) => s.text!).join() != text) {
    assert(false, 'markdown spans did not reconstruct the text');
    return [TextSpan(text: text, style: base)];
  }
  return spans;
}

/// One line of markdown: its quote marks, then a rule, a heading or writing.
List<_Run> _markdownLine(
    String line, int offset, TextStyle base, TextStyle marker, TextStyle inline) {
  final quote = _quoted(line);
  final runs = [if (quote > 0) _Run(offset, offset + quote, marker)];
  var body = base;
  if (quote > 0) {
    final ink = base.color ?? const Color(0xFF2B2B22);
    body = base.copyWith(color: ink.withValues(alpha: ink.a * 0.72));
  }
  final rest = line.substring(quote);
  final from = offset + quote;
  if (isRule(rest)) return runs..add(_Run(from, from + rest.length, marker));
  final heading = _headingLevel(rest);
  if (heading == 0) return runs..addAll(_inline(rest, from, body, marker, inline));
  final title = body.copyWith(
    fontWeight: FontWeight.w700,
    fontSize: (base.fontSize ?? 14) * _headingScale[heading - 1],
  );
  return runs
    ..add(_Run(from, from + heading + 1, marker))
    ..addAll(_inline(rest.substring(heading + 1), from + heading + 1, title, marker, inline));
}

/// [runs] with the links of [line] drawn as such over whatever else they are.
List<_Run> _withLinks(List<_Run> runs, String line, int offset, Color color, bool markdown) {
  final found = [
    for (final l in lineLinks(line, markdown: markdown))
      // `[words](address)` is drawn by its words, which [_inline] underlines.
      if (l.target is! WebTarget || line[l.start] != '[')
        (start: l.start + offset, end: l.end + offset, tag: l.target is TagTarget),
  ];
  if (found.isEmpty) return runs;
  final out = <_Run>[];
  for (final run in runs) {
    var at = run.start;
    for (final l in found) {
      final from = math.max(l.start, at), to = math.min(l.end, run.end);
      if (from >= to) continue;
      if (from > at) out.add(_Run(at, from, run.style));
      out.add(_Run(
          from,
          to,
          run.style.copyWith(
            color: color,
            fontStyle: FontStyle.normal,
            decoration: l.tag ? null : TextDecoration.underline,
            decorationColor: color.withValues(alpha: 0.5),
          )));
      at = to;
    }
    if (at < run.end) out.add(_Run(at, run.end, run.style));
  }
  return out;
}

/// What [CodeBlockPainter] paints around some of the writing.
enum MarkKind { code, quote, rule }

typedef Mark = ({MarkKind kind, TextRange range});

/// What in [text] has something painted around it: a code block, both its fences included or
/// to the end of an unclosed one; the lines of a quote; and a rule. A bare fence in a memo that
/// is not markdown is a region rather than code, and has nothing.
List<Mark> marksIn(String text, {bool markdown = false}) {
  final marks = <Mark>[];
  final fences = Fences(markdown);
  var offset = 0;
  int? code, quote;
  var quoteEnd = 0;
  void add(MarkKind kind, int from, int to) =>
      marks.add((kind: kind, range: TextRange(start: from, end: to)));
  void endQuote() {
    if (quote case final from?) add(MarkKind.quote, from, quoteEnd);
    quote = null;
  }

  for (final line in _lines(text)) {
    final end = offset + line.length;
    final reading = fences.past(line);
    final quoted = reading == Reading.markdown ? _quoted(line) : 0;
    if (quoted > 0) {
      quote ??= offset;
      quoteEnd = end;
    } else {
      endQuote();
    }
    if (reading == null) {
      if (code != null) {
        add(MarkKind.code, code, end);
        code = null;
      } else if (fences.inCode) {
        code = offset;
      }
    } else if (reading == Reading.markdown && isRule(line.substring(quoted))) {
      add(MarkKind.rule, offset, end);
    }
    offset = end + 1;
  }
  endQuote();
  if (code != null) add(MarkKind.code, code, text.length);
  return marks;
}

/// The fenced code blocks of [text], as character ranges.
List<TextRange> codeBlockRanges(String text, {bool markdown = false}) => [
      for (final m in marksIn(text, markdown: markdown))
        if (m.kind == MarkKind.code) m.range,
    ];

/// A table: where it stands in the memo, its rows with the header first, and how each column
/// stands. Shown as one while the memo is read; see `read_view.dart`.
class MemoTable {
  const MemoTable(this.start, this.end, this.rows, this.rowStarts, this.columns);
  final int start;
  final int end;
  final List<List<String>> rows;

  /// Where each row's line begins in the memo.
  final List<int> rowStarts;
  final List<TextAlign> columns;
}

/// The tables of [text]. **Read as `table` in the desktop's `markdown.rs` does.**
List<MemoTable> tablesIn(String text, {bool markdown = false}) {
  if (!text.contains('|')) return const [];
  final out = <MemoTable>[];
  final fences = Fences(markdown);
  // The lines of markdown that stand together, and where each begins.
  final held = <(int, String)>[];
  void take() {
    for (var i = 0; i + 1 < held.length; i++) {
      final head = _cells(held[i].$2);
      final columns = head == null ? null : _columns(held[i + 1].$2);
      if (columns == null || columns.length != head!.length) continue;
      final rows = [head];
      final starts = [held[i].$1];
      var next = i + 2;
      for (; next < held.length; next++) {
        final row = _cells(held[next].$2);
        if (row == null) break;
        rows.add(row);
        starts.add(held[next].$1);
      }
      final (at, last) = held[next - 1];
      out.add(MemoTable(starts.first, at + last.length, rows, starts, columns));
      i = next - 1;
    }
    held.clear();
  }

  var offset = 0;
  for (final line in _lines(text)) {
    if (fences.past(line) == Reading.markdown && _quoted(line) == 0) {
      held.add((offset, line));
    } else {
      take();
    }
    offset += line.length + 1;
  }
  take();
  return out;
}

/// The cells of a table's line, when it could be one. `\|` is a bar that divides nothing.
List<String>? _cells(String line) {
  if (!line.contains('|')) return null;
  var rest = line.trim();
  if (rest.startsWith('|')) rest = rest.substring(1);
  final out = [StringBuffer()];
  for (var i = 0; i < rest.length; i++) {
    if (rest[i] == r'\' && i + 1 < rest.length && rest[i + 1] == '|') {
      out.last.write(rest[++i]);
    } else if (rest[i] != '|') {
      out.last.write(rest[i]);
    } else if (i + 1 < rest.length) {
      out.add(StringBuffer());
    }
  }
  return [for (final cell in out) cell.toString().trim()];
}

final RegExp _columnMark = RegExp(r'^:?-+:?$');

/// How each column stands, from the `|---|:-:|` under a header; null for any other line.
List<TextAlign>? _columns(String line) {
  final cells = _cells(line);
  if (cells == null || !cells.every(_columnMark.hasMatch)) return null;
  return [
    for (final cell in cells)
      !cell.endsWith(':')
          ? TextAlign.left
          : cell.startsWith(':')
              ? TextAlign.center
              : TextAlign.right,
  ];
}

/// One rounded background behind each code block of [text], the whole width of the field —
/// what [markdownSpans] leaves out with `blockBackground: false` — the bar beside a quote, and
/// the line of a rule.
///
/// It lays the text out again to find where each block's lines landed, which is the only way
/// to know with lines that wrapped, so [text] must be the very span the field draws (its
/// `style` the field's base style) and the painter as wide as the field. Nothing is laid out for a memo without a code block. With
/// [scroll] it follows the field's scroll offset and repaints as it moves.
class CodeBlockPainter extends CustomPainter {
  CodeBlockPainter({
    required this.source,
    required this.text,
    required this.textScaler,
    required this.color,
    this.scroll,
    this.inset = 0,
    this.line = Colors.transparent,
    bool markdown = false,
    List<Mark>? marks,
  })  : marks = marks ?? marksIn(source, markdown: markdown),
        super(repaint: scroll);

  /// The plain memo, which decides where the blocks are; [text] is how it is drawn.
  final String source;
  final InlineSpan text;
  final TextScaler textScaler;
  final Color color;
  final ScrollController? scroll;

  /// How far the background reaches past the text on either side, where there is room.
  final double inset;

  /// The colour of a quote's bar and of a rule.
  final Color line;
  final List<Mark> marks;

  List<TextRange> get ranges =>
      [for (final m in marks) if (m.kind == MarkKind.code) m.range];

  /// Top, bottom and right of each mark's writing, kept: scrolling repaints this every frame, and laying the
  /// whole memo out again each time is what made a long one stutter.
  List<(MarkKind, double, double, double)>? _bands;
  double _bandsWidth = 0;

  List<(MarkKind, double, double, double)> _measure(double width) {
    final base = text.style;
    final painter = TextPainter(
      text: text,
      textDirection: TextDirection.ltr,
      textScaler: textScaler,
      // What `EditableText` lays its text out with, so a `TextField` and a `SelectableText`
      // alike: every line forced to the body's height, a heading's included. Left out, a
      // heading line came out taller here than on screen and every block under it was
      // painted half a line low.
      strutStyle: base == null ? null : StrutStyle.fromTextStyle(base, forceStrutHeight: true),
    )..layout(maxWidth: width);
    final bands = <(MarkKind, double, double, double)>[];
    for (final (:kind, :range) in marks) {
      final boxes = painter.getBoxesForSelection(
        TextSelection(baseOffset: range.start, extentOffset: range.end),
      );
      if (boxes.isEmpty) continue;
      final top = boxes.map((b) => b.top).reduce(math.min);
      final bottom = boxes.map((b) => b.bottom).reduce(math.max);
      final right = boxes.map((b) => b.right).reduce(math.max);
      bands.add((kind, top, bottom, right));
    }
    painter.dispose();
    return bands;
  }

  @override
  void paint(Canvas canvas, Size size) {
    if (marks.isEmpty) return;
    var bands = _bands;
    if (bands == null || _bandsWidth != size.width) {
      bands = _bands = _measure(size.width);
      _bandsWidth = size.width;
    }
    final controller = scroll;
    final dy = controller != null && controller.hasClients ? controller.offset : 0.0;
    final paint = Paint()..color = color;
    final ruled = Paint()..color = line;
    for (final (kind, top, bottom, right) in bands) {
      switch (kind) {
        case MarkKind.code:
          canvas.drawRRect(
            RRect.fromLTRBR(-inset, top - dy - 2, size.width + inset, bottom - dy + 2,
                const Radius.circular(6)),
            paint,
          );
        case MarkKind.quote:
          canvas.drawRRect(
            RRect.fromLTRBR(-10, top - dy, -7, bottom - dy, const Radius.circular(2)),
            ruled,
          );
        case MarkKind.rule:
          final middle = (top + bottom) / 2 - dy;
          canvas.drawRect(Rect.fromLTRB(right + 6, middle - 0.75, size.width, middle + 0.75), ruled);
      }
    }
  }

  @override
  bool shouldRepaint(CodeBlockPainter old) =>
      old.source != source ||
      old.text != text ||
      old.color != color ||
      old.line != line ||
      !listEquals(old.marks, marks) ||
      old.textScaler != textScaler ||
      old.scroll != scroll;
}

/// How tall [text] stands in a body field [width] wide: the measurement a photo standing in
/// the writing is placed by.
///
/// Laid out the way `EditableText` lays out the field, or the photo lands beside the wrong
/// words: with the system's text size (Android's font size setting scales the field and did
/// not scale this, so on a phone set larger than default a photo in the writing sat over the
/// lines above its room), with the field's forced line height, and with the markdown drawn as
/// the field draws it — a heading or a code line wraps at a different point than plain text.
/// A line is styled by what comes before it only, so a prefix's spans are exactly the start
/// of the whole memo's.
double heightAsDrawn(
  String text, {
  required double width,
  required TextStyle base,
  required Color marker,
  required Color codeBackground,
  required TextScaler textScaler,
  bool markdown = false,
}) {
  if (text.isEmpty) return 0;
  final painter = TextPainter(
    text: TextSpan(
      style: base,
      children: markdownSpans(
        text,
        base: base,
        marker: marker,
        codeBackground: codeBackground,
        blockBackground: false,
        markdown: markdown,
      ),
    ),
    textDirection: TextDirection.ltr,
    textScaler: textScaler,
    strutStyle: StrutStyle.fromTextStyle(base, forceStrutHeight: true),
  )..layout(maxWidth: width);
  final height = painter.height;
  painter.dispose();
  return height;
}

/// The lines of `text`, without their newlines. Unlike `split('\n')` this keeps a trailing
/// empty line, which matters because the offsets have to add up to the whole string.
List<String> _lines(String text) => text.split('\n');

/// 1..6 for a heading line, 0 for anything else. `#` with no space after it is not one —
/// `#tag` is a word, not a title.
int _headingLevel(String line) {
  var level = 0;
  while (level < line.length && line.codeUnitAt(level) == 0x23) {
    level++;
  }
  if (level == 0 || level > 6) return 0;
  if (level >= line.length || line.codeUnitAt(level) != 0x20) return 0;
  return level;
}

/// Emphasis inside one line. Longest markers first, so `**bold**` is not two italics, and a
/// link before the single marks, so the `_` in an address starts none. An underscore inside a
/// word is part of it, as on the desktop: `a_b and c_d` is no italic.
final RegExp _inlinePattern = RegExp(
  r'(\*\*)(?=\S)(.+?)(?<=\S)(\*\*)'
  r'|(?<![\p{L}\p{N}_])(__)(?=[^\s_])(.+?)(?<=[^\s_])(__)(?![\p{L}\p{N}_])'
  r'|(~~)(?=\S)(.+?)(?<=\S)(~~)'
  r'|(`)([^`]+)(`)'
  r'|(\[)([^\]]+)(\]\([^)\s]+\))'
  r'|(\*)(?=\S)([^*]+?)(?<=\S)(\*)'
  r'|(?<![\p{L}\p{N}_])(_)(?=[^\s_])(.+?)(?<=[^\s_])(_)(?![\p{L}\p{N}_])',
  unicode: true,
);

List<_Run> _inline(
  String line,
  int lineStart,
  TextStyle base,
  TextStyle marker,
  TextStyle mono,
) {
  final runs = <_Run>[];
  var at = 0;
  for (final m in _inlinePattern.allMatches(line)) {
    if (m.start > at) runs.add(_Run(lineStart + at, lineStart + m.start, base));
    // Which alternative matched decides the style; the groups come in threes.
    final TextStyle inner;
    if (m.group(1) != null || m.group(4) != null) {
      inner = base.copyWith(fontWeight: FontWeight.w700);
    } else if (m.group(7) != null) {
      inner = base.copyWith(decoration: TextDecoration.lineThrough);
    } else if (m.group(10) != null) {
      inner = mono.merge(TextStyle(fontSize: base.fontSize));
    } else if (m.group(13) != null) {
      inner = base.copyWith(
        decoration: TextDecoration.underline,
        decorationColor: marker.color,
      );
    } else {
      inner = base.copyWith(fontStyle: FontStyle.italic);
    }
    final opening = [1, 4, 7, 10, 13, 16, 19].firstWhere((g) => m.group(g) != null);
    final open = m.group(opening)!;
    final close = m.group(opening + 2)!;
    final openEnd = m.start + open.length;
    final closeStart = m.end - close.length;
    runs.add(_Run(lineStart + m.start, lineStart + openEnd, marker.merge(inner).copyWith(color: marker.color)));
    runs.add(_Run(lineStart + openEnd, lineStart + closeStart, inner));
    runs.add(_Run(lineStart + closeStart, lineStart + m.end, marker.merge(inner).copyWith(color: marker.color)));
    at = m.end;
  }
  if (at < line.length) runs.add(_Run(lineStart + at, lineStart + line.length, base));
  return runs;
}

/// A body field that draws its own markdown as it is typed.
///
/// Only the drawing changes: [text] is the plain string with every marker in it, which is
/// what gets saved and what the other device opens.
class MarkdownEditingController extends TextEditingController {
  MarkdownEditingController({
    super.text,
    required this.marker,
    required this.codeBackground,
    this.blockBackground = true,
    this.markdown = false,
  });

  /// Whether the whole memo is markdown.
  bool markdown;

  /// Off where the field paints whole blocks behind itself; see [markdownSpans].
  final bool blockBackground;

  /// Colour for the markers themselves — faded against the writing they wrap. Not final:
  /// the note's paper colour can be changed while it is open, and the ink goes with it.
  Color marker;
  Color codeBackground;

  /// The whole text as it is drawn.
  List<TextSpan> spans(TextStyle base) => markdownSpans(
        text,
        base: base,
        marker: marker,
        codeBackground: codeBackground,
        blockBackground: blockBackground,
        markdown: markdown,
      );

  @override
  TextSpan buildTextSpan({
    required BuildContext context,
    TextStyle? style,
    required bool withComposing,
  }) {
    final base = style ?? const TextStyle();
    final spans = this.spans(base);
    // A phone keyboard composes nearly every word, so the styling has to stand while it
    // does; only the framework's own underline goes on top.
    final composing =
        withComposing && !value.composing.isCollapsed && value.isComposingRangeValid;
    return TextSpan(
      style: base,
      children: composing ? _underlined(spans, value.composing) : spans,
    );
  }
}

/// [spans] with what falls inside [range] underlined, the way a field marks what the
/// keyboard is still composing.
List<TextSpan> _underlined(List<TextSpan> spans, TextRange range) {
  final out = <TextSpan>[];
  var at = 0;
  for (final span in spans) {
    final text = span.text!, style = span.style;
    final from = (range.start - at).clamp(0, text.length);
    final to = (range.end - at).clamp(0, text.length);
    at += text.length;
    if (from >= to) {
      out.add(span);
      continue;
    }
    final had = style?.decoration;
    final marked = (style ?? const TextStyle()).copyWith(
      decoration: TextDecoration.combine([if (had != null) had, TextDecoration.underline]),
    );
    if (from > 0) out.add(TextSpan(text: text.substring(0, from), style: style));
    out.add(TextSpan(text: text.substring(from, to), style: marked));
    if (to < text.length) out.add(TextSpan(text: text.substring(to), style: style));
  }
  return out;
}
