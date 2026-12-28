/// A memo with a table in it, while nobody is writing in it: a field cannot draw one, so the
/// memo is shown here until it is tapped, and all but its tables as the field draws it.
library;

import 'dart:math' show max;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show RenderParagraph;

import '../links.dart';
import '../markdown_style.dart';
import '../src/rust/api.dart';

class ReadView extends StatelessWidget {
  const ReadView({
    super.key,
    required this.text,
    required this.tables,
    required this.controller,
    required this.style,
    required this.photos,
    required this.photo,
    required this.scroll,
    required this.onLink,
    required this.onWrite,
  });

  final String text;
  final List<MemoTable> tables;

  /// The field's own, for the colours and how the text is styled.
  final MarkdownEditingController controller;
  final TextStyle style;

  /// Those standing in the writing, and how one is drawn at the top of its lines.
  final List<FfiAttachment> photos;
  final Widget Function(FfiAttachment photo) photo;
  final ScrollController scroll;
  final void Function(Target target) onLink;

  /// Tapped somewhere to write, at this letter of the memo.
  final void Function(int offset) onWrite;

  @override
  Widget build(BuildContext context) {
    final spans = controller.spans(style);
    final marks = marksIn(text, markdown: controller.markdown);
    final found = links(text, markdown: controller.markdown);
    void tapped(int offset, bool on) {
      final link = on
          ? found.where((l) => l.start <= offset && offset < l.end).firstOrNull
          : null;
      link == null ? onWrite(offset) : onLink(link.target);
    }

    // Where each line begins, for the photos, whose lines start a piece of their own.
    final lines = [0, for (final m in '\n'.allMatches(text)) m.end];
    final cuts = <int, List<FfiAttachment>>{};
    for (final p in photos) {
      final line = p.anchorLine.clamp(0, lines.length - 1);
      cuts.putIfAbsent(lines[line], () => []).add(p);
    }

    final pieces = <Widget>[];
    void write(int from, int to) {
      final starts = [from, ...cuts.keys.where((c) => c > from && c <= to).toList()..sort()];
      for (final (i, start) in starts.indexed) {
        // The newline before the next piece is the end of this one's last line.
        final end = i + 1 < starts.length ? starts[i + 1] - 1 : to;
        pieces.add(_Writing(
          start: start,
          spans: _between(spans, start, end),
          marks: [
            for (final m in marks)
              if (m.range.start < end && m.range.end > start)
                (
                  kind: m.kind,
                  range: TextRange(
                    start: max(m.range.start, start) - start,
                    end: (m.range.end < end ? m.range.end : end) - start,
                  )
                ),
          ],
          source: text.substring(start, end),
          style: style,
          controller: controller,
          photos: [for (final p in cuts[start] ?? const <FfiAttachment>[]) photo(p)],
          onTap: tapped,
        ));
      }
    }

    var at = 0;
    for (final table in tables) {
      if (table.start > at) write(at, table.start - 1);
      pieces.add(_TableView(
        table: table,
        style: style,
        controller: controller,
        onLink: onLink,
        onWrite: onWrite,
      ));
      at = table.end + 1;
    }
    if (at <= text.length) write(at, text.length);

    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: () => onWrite(text.length),
      child: SizedBox.expand(
        child: SingleChildScrollView(
          controller: scroll,
          clipBehavior: Clip.none,
          child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: pieces),
        ),
      ),
    );
  }
}

/// The part of [spans] between two letters of the text they make up.
List<TextSpan> _between(List<TextSpan> spans, int from, int to) {
  final out = <TextSpan>[];
  var at = 0;
  for (final span in spans) {
    final text = span.text!;
    final start = (from - at).clamp(0, text.length), end = (to - at).clamp(0, text.length);
    if (start < end) out.add(TextSpan(text: text.substring(start, end), style: span.style));
    at += text.length;
    if (at >= to) break;
  }
  return out;
}

/// The letter under a tap on a [Text], and whether the tap was on it rather than beside it.
({int offset, bool on})? _letterAt(BuildContext context, Offset global) {
  RenderParagraph? paragraph;
  void visit(RenderObject o) {
    if (o is RenderParagraph) {
      paragraph ??= o;
    } else {
      o.visitChildren(visit);
    }
  }

  final root = context.findRenderObject();
  if (root != null) visit(root);
  final p = paragraph;
  if (p == null) return null;
  final local = p.globalToLocal(global);
  final offset = p.getPositionForOffset(local).offset;
  // The nearest edge may be the one after the letter that was touched.
  for (final at in [offset, offset - 1]) {
    if (at < 0) continue;
    final boxes = p.getBoxesForSelection(TextSelection(baseOffset: at, extentOffset: at + 1));
    if (boxes.any((b) => b.toRect().inflate(2).contains(local))) return (offset: at, on: true);
  }
  return (offset: offset, on: false);
}

class _Writing extends StatelessWidget {
  const _Writing({
    required this.start,
    required this.spans,
    required this.marks,
    required this.source,
    required this.style,
    required this.controller,
    required this.photos,
    required this.onTap,
  });

  final int start;
  final List<TextSpan> spans;
  final List<Mark> marks;
  final String source;
  final TextStyle style;
  final MarkdownEditingController controller;
  final List<Widget> photos;
  final void Function(int offset, bool on) onTap;

  @override
  Widget build(BuildContext context) {
    final span = TextSpan(style: style, children: spans);
    final writing = Builder(
      builder: (context) => GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapUp: (d) {
          final at = _letterAt(context, d.globalPosition);
          if (at != null) onTap(start + at.offset, at.on);
        },
        child: CustomPaint(
          painter: CodeBlockPainter(
            source: source,
            text: span,
            textScaler: MediaQuery.textScalerOf(context),
            color: controller.codeBackground,
            line: controller.marker,
            marks: marks,
          ),
          child: Text.rich(span, strutStyle: StrutStyle.fromTextStyle(style, forceStrutHeight: true)),
        ),
      ),
    );
    if (photos.isEmpty) return writing;
    return Stack(clipBehavior: Clip.none, children: [writing, ...photos]);
  }
}

class _TableView extends StatelessWidget {
  const _TableView({
    required this.table,
    required this.style,
    required this.controller,
    required this.onLink,
    required this.onWrite,
  });

  final MemoTable table;
  final TextStyle style;
  final MarkdownEditingController controller;
  final void Function(Target target) onLink;
  final void Function(int offset) onWrite;

  /// Under this a column is a letter or two wide; a table of many is scrolled instead.
  static const double _narrowest = 72;

  @override
  Widget build(BuildContext context) {
    final count = table.columns.length;
    // Room by its longest cell, within reason: one long remark must not leave the rest a
    // letter wide. As on the desktop.
    int width(String cell) => cell.runes.fold(0, (w, c) => w + (c < 0x80 ? 1 : 2));
    final shares = [
      for (var i = 0; i < count; i++)
        table.rows.map((r) => i < r.length ? width(r[i]) : 0).reduce(max).clamp(4, 20) +
            3.0 // the room at a cell's sides, or a short word broke in two
    ];
    final line = controller.marker.withValues(alpha: 0.35);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: LayoutBuilder(
        builder: (context, box) => SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: SizedBox(
            width: max(box.maxWidth, _narrowest * count),
            child: Table(
              border: TableBorder.all(color: line, borderRadius: BorderRadius.circular(6)),
              columnWidths: {for (final (i, s) in shares.indexed) i: FlexColumnWidth(s)},
              defaultVerticalAlignment: TableCellVerticalAlignment.middle,
              children: [
                for (final (n, row) in table.rows.indexed)
                  TableRow(
                    decoration: n > 0 ? null : BoxDecoration(color: controller.codeBackground),
                    children: [
                      for (var i = 0; i < count; i++)
                        _cell(n, i < row.length ? row[i] : '', table.columns[i]),
                    ],
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _cell(int row, String cell, TextAlign align) {
    final drawn = <TextSpan>[];
    // Where each run stands in the cell as it was written: the marks are left out.
    final from = <int>[];
    var at = 0;
    for (final span in markdownSpans(
      cell,
      base: row == 0 ? style.copyWith(fontWeight: FontWeight.w700) : style,
      marker: controller.marker,
      codeBackground: controller.codeBackground,
      markdown: true,
    )) {
      if (span.style?.color != controller.marker) {
        drawn.add(span);
        from.add(at);
      }
      at += span.text!.length;
    }
    int written(int shown) {
      for (final (i, span) in drawn.indexed) {
        if (shown < span.text!.length) return from[i] + shown;
        shown -= span.text!.length;
      }
      return cell.length;
    }

    return Builder(
      builder: (context) => GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapUp: (d) {
          final hit = _letterAt(context, d.globalPosition);
          if (hit != null && hit.on) {
            final offset = written(hit.offset);
            for (final l in lineLinks(cell, markdown: true)) {
              if (l.start <= offset && offset < l.end) return onLink(l.target);
            }
          }
          onWrite(table.rowStarts[row]);
        },
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
          child: Text.rich(TextSpan(style: style, children: drawn), textAlign: align),
        ),
      ),
    );
  }
}
