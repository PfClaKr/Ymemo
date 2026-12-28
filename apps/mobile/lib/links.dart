/// What in a memo leads somewhere: web addresses, `[[other memos]]` and `#tags`.
///
/// **Same rules as `links.rs` in the core**: a memo has to lead to the same places on both.
library;

import 'markdown_style.dart';
import 'memo_title.dart';
import 'src/rust/api.dart';

/// Where a link goes.
sealed class Target {
  const Target(this.to);
  final String to;

  @override
  bool operator ==(Object other) => other.runtimeType == runtimeType && (other as Target).to == to;
  @override
  int get hashCode => Object.hash(runtimeType, to);
  @override
  String toString() => '$runtimeType($to)';
}

/// An `http(s)` address, ready to open.
class WebTarget extends Target {
  const WebTarget(super.to);
}

/// Another memo, by its title.
class MemoTarget extends Target {
  const MemoTarget(super.to);
}

/// A tag, without its `#`.
class TagTarget extends Target {
  const TagTarget(super.to);
}

/// One link, as the characters of the text it is written in.
typedef Link = ({int start, int end, Target target});

/// Every link in a memo's body, in order. Code has none.
List<Link> links(String body, {required bool markdown}) {
  final out = <Link>[];
  final fences = Fences(markdown);
  var at = 0;
  for (final line in body.split('\n')) {
    final reading = fences.past(line);
    if (reading != null && reading != Reading.code) {
      for (final l in lineLinks(line, markdown: reading == Reading.markdown)) {
        out.add((start: l.start + at, end: l.end + at, target: l.target));
      }
    }
    at += line.length + 1;
  }
  return out;
}

/// What every link has in it somewhere, so that most lines are not walked at all.
final RegExp _hint = RegExp(r'\[|#|https?://|www\.', caseSensitive: false);

/// The links on one line; [markdown] also reads `[words](address)` and skips `code`.
List<Link> lineLinks(String line, {required bool markdown}) {
  final out = <Link>[];
  if (!_hint.hasMatch(line)) return out;
  var at = 0;
  while (at < line.length) {
    final c = line[at];
    if (markdown && c == r'\') {
      at += 2;
      continue;
    }
    if (markdown && c == '`') {
      final end = line.indexOf('`', at + 1);
      at = end < 0 ? at + 1 : end + 1;
      continue;
    }
    final found = switch (c) {
      '[' => _memoLink(line, at) ?? (markdown ? _labelled(line, at) : null),
      '#' => _tag(line, at),
      'h' || 'H' || 'w' || 'W' => _address(line, at),
      _ => null,
    };
    if (found == null) {
      at++;
      continue;
    }
    // Labelled, and leading nowhere this app opens: passed over whole.
    if (found.target case final target?) out.add((start: at, end: found.end, target: target));
    at = found.end;
  }
  return out;
}

typedef _Found = ({int end, Target? target})?;

final RegExp _memoPattern = RegExp(r'\[\[([^\[\]]*)\]\]');
final RegExp _labelledPattern = RegExp(r'\[[^\[\]]+\]\(([^)\s]+)\)');

/// `[[title]]`.
_Found _memoLink(String line, int at) {
  final m = _memoPattern.matchAsPrefix(line, at);
  final name = m?[1]!.trim() ?? '';
  return name.isEmpty ? null : (end: m!.end, target: MemoTarget(name));
}

/// `[words](address)`.
_Found _labelled(String line, int at) {
  final m = _labelledPattern.matchAsPrefix(line, at);
  if (m == null) return null;
  final to = web(m[1]!);
  return (end: m.end, target: to == null ? null : WebTarget(to));
}

final RegExp _tagPattern = RegExp(r'#([\p{Alphabetic}\p{N}_][\p{Alphabetic}\p{N}_\-/]*)', unicode: true);
final RegExp _letter = RegExp(r'\p{Alphabetic}', unicode: true);
final RegExp _tagBefore = RegExp(r'[\s(\[{,]');

/// `#word`, at the start of a word. Not a number: `#1` counts something.
_Found _tag(String line, int at) {
  if (at > 0 && !_tagBefore.hasMatch(line[at - 1])) return null;
  final m = _tagPattern.matchAsPrefix(line, at);
  if (m == null) return null;
  // `#a#b` is neither; the second hash would otherwise be left out of what was meant.
  if (m.end < line.length && line[m.end] == '#') return null;
  final name = m[1]!.replaceFirst(RegExp(r'[-/]+$'), '');
  if (!_letter.hasMatch(name)) return null;
  return (end: at + 1 + name.length, target: TagTarget(name));
}

final RegExp _inAddress = RegExp(r'[A-Za-z0-9/@.\-_]');
final RegExp _head = RegExp(r'https?://|www\.', caseSensitive: false);
final RegExp _addressEnds = RegExp(r'[\s\x00-\x1f\x7f-\x9f<>"`{}|\\^]');
final RegExp _asciiWord = RegExp(r'[A-Za-z0-9]');
final RegExp _hostStarts = RegExp(r'[\p{Alphabetic}\p{N}\[]', unicode: true);

/// A bare web address: `https://…`, or `www.…`.
_Found _address(String line, int at) {
  if (at > 0 && _inAddress.hasMatch(line[at - 1])) return null;
  final head = _head.matchAsPrefix(line, at);
  if (head == null) return null;
  var end = head.end;
  var inHost = true;
  for (; end < line.length; end++) {
    final c = line[end];
    if (_addressEnds.hasMatch(c)) break;
    // A Korean particle on the end of a host is not part of it: "a.com에서".
    if (inHost && c.codeUnitAt(0) > 0x7f && end > head.end && _asciiWord.hasMatch(line[end - 1])) {
      break;
    }
    if ('/?#'.contains(c)) inHost = false;
  }
  end = at + _endOfAddress(line.substring(at, end));
  final host = end <= head.end ? '' : line.substring(head.end, end).split(RegExp('[/?#]')).first;
  if (!host.startsWith(_hostStarts)) return null;
  if (head[0]!.toLowerCase() == 'www.' && !host.contains('.')) return null;
  final to = web(line.substring(at, end));
  return (end: end, target: to == null ? null : WebTarget(to));
}

/// Where an address ends once the sentence around it is taken off: `(see https://a.b).`
int _endOfAddress(String text) {
  int count(String kept, String c) => c.allMatches(kept).length;
  var kept = text;
  while (kept.isNotEmpty) {
    final c = kept[kept.length - 1];
    final extra = switch (c) {
      ')' => count(kept, ')') > count(kept, '('),
      ']' => count(kept, ']') > count(kept, '['),
      _ => ".,;:!?'*~…。、」』”’".contains(c),
    };
    if (!extra) break;
    kept = kept.substring(0, kept.length - 1);
  }
  return kept.length;
}

/// [address] as something to hand to a browser. Nothing but the web: a memo may come from
/// elsewhere, and a link in it must not start another app.
String? web(String address) {
  if (address.contains(RegExp(r'[\s\x00-\x1f\x7f-\x9f]'))) return null;
  final low = address.toLowerCase();
  if (low.startsWith('https://') || low.startsWith('http://')) return address;
  return low.startsWith('www.') ? 'https://$address' : null;
}

/// The tags of a memo, each once however it is capitalised, as first written.
List<String> tags(String body, {required bool markdown}) {
  if (!body.contains('#')) return const [];
  final out = <String, String>{};
  final fences = Fences(markdown);
  for (final line in body.split('\n')) {
    final reading = fences.past(line);
    if (reading == null || reading == Reading.code || !line.contains('#')) continue;
    for (final l in lineLinks(line, markdown: reading == Reading.markdown)) {
      if (l.target case TagTarget(:final to)) out.putIfAbsent(to.toLowerCase(), () => to);
    }
  }
  return out.values.toList();
}

/// Every tag of [memos], the most used first.
List<String> allTags(List<FfiMemo> memos) {
  final names = <String, String>{};
  final counts = <String, int>{};
  for (final memo in memos) {
    for (final tag in tags(memo.body, markdown: memo.markdown)) {
      final key = tag.toLowerCase();
      names.putIfAbsent(key, () => tag);
      counts[key] = (counts[key] ?? 0) + 1;
    }
  }
  final keys = names.keys.toList()
    ..sort((a, b) {
      final most = counts[b]!.compareTo(counts[a]!);
      return most != 0 ? most : a.compareTo(b);
    });
  return [for (final key in keys) names[key]!];
}

/// The tag a search asks for: `#word` and nothing else.
String? tagQuery(String query) => RegExp(r'^#([^\s#]+)$').firstMatch(query.trim())?[1];

/// The memos a search for the tag [name] finds: those that carry it, or while it is still
/// being typed and none does, those whose tag begins that way.
List<FfiMemo> withTag(List<FfiMemo> memos, String name) {
  final want = name.toLowerCase();
  final tagged = [
    for (final m in memos)
      (m, [for (final t in tags(m.body, markdown: m.markdown)) t.toLowerCase()]),
  ];
  final exact = [for (final (m, has) in tagged) if (has.contains(want)) m];
  if (exact.isNotEmpty) return exact;
  return [for (final (m, has) in tagged) if (has.any((t) => t.startsWith(want))) m];
}

/// What a memo is called in a link, whole: its title, or the first line of its writing.
String linkName(FfiMemo memo) =>
    memo.title.trim().isEmpty || memo.title == firstLine(memo.body, markdown: memo.markdown)
        ? titleLine(memo.body, markdown: memo.markdown)
        : memo.title.trim();

/// The memo `[[name]]` leads to. Of several called that, the one last written in.
FfiMemo? findMemo(List<FfiMemo> memos, String name) {
  final want = _words(name);
  FfiMemo? found;
  for (final m in memos) {
    if (_words(linkName(m)) != want && _words(m.title) != want) continue;
    if (found == null || m.updatedAt >= found.updatedAt) found = m;
  }
  return found;
}

/// What has been typed of a memo link the caret at [at] is still inside of, and where that
/// began: `[[회` with nothing closing it.
({int start, String typed})? beingLinked(String body, int at) {
  if (at < 2 || at > body.length) return null;
  final from = body.lastIndexOf('\n', at - 1) + 1;
  final line = body.substring(from, at);
  final open = line.lastIndexOf('[[');
  if (open < 0) return null;
  final typed = line.substring(open + 2);
  final to = body.indexOf('\n', at);
  final rest = body.substring(at, to < 0 ? body.length : to);
  // The caret put into a link that is whole is not typing one.
  if (typed.contains(RegExp(r'[\[\]]')) || RegExp(r'^(\s*\]|[^\[\]]*\]\])').hasMatch(rest)) {
    return null;
  }
  return (start: from + open, typed: typed);
}

/// Memos to offer for a link being typed, the ones whose name begins that way first.
List<String> suggest(List<FfiMemo> memos, String typed, {required String except, int most = 8}) {
  final want = typed.trim().toLowerCase();
  final found = <({bool later, FfiMemo memo, String name})>[];
  for (final m in memos) {
    if (m.id == except) continue;
    final name = linkName(m);
    // A bracket in a name would end the link early.
    if (name.isEmpty || name.contains(RegExp(r'[\[\]]'))) continue;
    final at = name.toLowerCase().indexOf(want);
    if (at >= 0) found.add((later: at > 0, memo: m, name: name));
  }
  found.sort((a, b) {
    if (a.later != b.later) return a.later ? 1 : -1;
    final newest = b.memo.updatedAt.compareTo(a.memo.updatedAt);
    return newest != 0 ? newest : a.name.compareTo(b.name);
  });
  final out = <String, String>{};
  for (final f in found) {
    if (out.length < most) out.putIfAbsent(_words(f.name), () => f.name);
  }
  return out.values.toList();
}

/// A name whatever its case, spacing and emphasis: a link is written from a heading as it
/// reads. `same` in the core.
String _words(String s) =>
    s.replaceAll(RegExp('[*`~]'), '').toLowerCase().trim().split(RegExp(r'\s+')).join(' ');
