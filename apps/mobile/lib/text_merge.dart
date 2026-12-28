/// Putting two edits of the same text together.
library;

import 'dart:math' show max, min;

/// [base] became [theirs] in the vault while it became [mine] in the field: both edits, or
/// [mine] alone where they touch the same place. What was typed is one replaced stretch; the
/// vault's may be several, from a device that was away for a while.
String mergeEdits({required String base, required String theirs, required String mine}) {
  if (mine == base || mine == theirs) return theirs;
  if (theirs == base) return mine;
  final m = _Edit.between(base, mine);
  final edits = _editsBetween(base, theirs);
  final before = edits.where((t) => t.end <= m.start && m.end > t.start);
  final after = edits.where((t) => m.end <= t.start);
  final out = StringBuffer();
  var at = 0;
  for (final e in [...before, m, ...after]) {
    out.write(base.substring(at, e.start));
    out.write(e.text);
    at = e.end;
  }
  out.write(base.substring(at));
  return out.toString();
}

/// Where a caret at [offset] in [from] belongs once the text is [to].
int movedCaret(int offset, {required String from, required String to}) {
  var shift = 0;
  for (final e in _editsBetween(from, to)) {
    if (offset <= e.start) break;
    if (offset < e.end) return e.start + shift + min(offset - e.start, e.text.length);
    shift += e.text.length - (e.end - e.start);
  }
  return offset + shift;
}

/// What turned [base] into [next], one edit for each run of changed lines, in order.
List<_Edit> _editsBetween(String base, String next) {
  final whole = _Edit.between(base, next);
  // The last line with a break like the others: with none it differed from itself as soon as
  // a line was added under it, and what was typed at its end went to the end of that one.
  final a = _lines('$base\n'), b = _lines('$next\n');
  var head = 0;
  while (head < a.length && head < b.length && a[head] == b[head]) {
    head++;
  }
  var tail = 0;
  while (tail < min(a.length, b.length) - head &&
      a[a.length - 1 - tail] == b[b.length - 1 - tail]) {
    tail++;
  }
  final n = a.length - head - tail, m = b.length - head - tail;
  // The table below is n × m; past this a rewrite that large is one edit.
  if (n * m == 0 || n * m > 1000000) return [whole];

  // Longest common run of lines from each pair of positions to the end.
  final common = List.generate(n + 1, (_) => List.filled(m + 1, 0));
  for (var i = n - 1; i >= 0; i--) {
    for (var j = m - 1; j >= 0; j--) {
      common[i][j] = a[head + i] == b[head + j]
          ? common[i + 1][j + 1] + 1
          : max(common[i + 1][j], common[i][j + 1]);
    }
  }
  final edits = <_Edit>[];
  var offset = a.take(head).fold(0, (sum, line) => sum + line.length);
  final was = <String>[], now = <String>[];
  void close() {
    // As many lines as before: each was changed on its own, so each can be kept on its own.
    final pairs = was.length == now.length
        ? [for (var k = 0; k < was.length; k++) (was[k], now[k])]
        : [(was.join(), now.join())];
    for (final (old, next) in pairs) {
      final e = _Edit.between(old, next);
      edits.add(_Edit(offset + e.start, offset + e.end, e.text).within(base));
      offset += old.length;
    }
    was.clear();
    now.clear();
  }

  var i = 0, j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && a[head + i] == b[head + j]) {
      close();
      offset += a[head + i].length;
      i++;
      j++;
    } else if (j == m || (i < n && common[i + 1][j] >= common[i][j + 1])) {
      was.add(a[head + i++]);
    } else {
      now.add(b[head + j++]);
    }
  }
  close();
  return edits;
}

/// [text] in lines, each with its line break.
List<String> _lines(String text) =>
    [for (final line in RegExp(r'[^\n]*\n|[^\n]+').allMatches(text)) line[0]!];

/// `base[start, end)` replaced by [text].
class _Edit {
  const _Edit(this.start, this.end, this.text);

  factory _Edit.between(String base, String next) {
    final shorter = min(base.length, next.length);
    var head = 0;
    while (head < shorter && base.codeUnitAt(head) == next.codeUnitAt(head)) {
      head++;
    }
    var tail = 0;
    while (tail < shorter - head &&
        base.codeUnitAt(base.length - 1 - tail) == next.codeUnitAt(next.length - 1 - tail)) {
      tail++;
    }
    return _Edit(head, base.length - tail, next.substring(head, next.length - tail));
  }

  /// This edit of `base` and a last line break, as one of [base] alone: the lines it adds or
  /// takes at the end go with the break before them instead of the one after.
  _Edit within(String base) {
    if (end <= base.length) return this;
    return start > base.length
        ? _Edit(start - 1, end - 1, '\n${text.substring(0, text.length - 1)}')
        : _Edit(start - 1, end - 1, text);
  }

  final int start;
  final int end;
  final String text;
}

/// How many blank lines follow the first [after] lines of [body], [most] at most: the room a
/// photo in the writing stands in. Counted as the core's `close_gap` counts them.
int blankLinesAt(String body, int after, [int? most]) {
  final lines = body.split('\n');
  if (after >= lines.length) return 0;
  final rest = lines.sublist(after);
  var blanks = rest.takeWhile((l) => l.trim().isEmpty).length;
  // The piece after the last newline is not a line of its own.
  if (blanks > rest.length - 1) blanks = rest.length - 1;
  return most != null && blanks > most ? most : blanks;
}
