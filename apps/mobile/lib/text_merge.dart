/// Putting two edits of the same text together.
library;

import 'dart:math' show min;

/// [base] became [theirs] in the vault while it became [mine] in the field: both edits, or
/// [mine] alone when they touch the same place. Each edit is taken as one replaced stretch,
/// which is what typing and a photo's room are.
String mergeEdits({required String base, required String theirs, required String mine}) {
  if (mine == base || mine == theirs) return theirs;
  if (theirs == base) return mine;
  final t = _Edit.between(base, theirs);
  final m = _Edit.between(base, mine);
  if (m.end <= t.start) return mine.substring(0, m.start + m.text.length) + theirs.substring(m.end);
  if (t.end <= m.start) return theirs.substring(0, t.start + t.text.length) + mine.substring(t.end);
  return mine;
}

/// Where a caret at [offset] in [from] belongs once the text is [to].
int movedCaret(int offset, {required String from, required String to}) {
  final e = _Edit.between(from, to);
  if (offset <= e.start) return offset;
  if (offset >= e.end) return offset + to.length - from.length;
  return min(offset, e.start + e.text.length);
}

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

  final int start;
  final int end;
  final String text;
}
