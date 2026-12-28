/// How a memo reads when it has no title of its own.
///
/// The phone has a title field and leaving it empty is the ordinary way to use it; a sticky
/// on the desktop has no such field and reads by the first line of what is written on it.
/// Without this, a phoneful of memos arrives as a column of "New memo" — in the list and on
/// the home screen alike. Nothing here changes a memo: the stored title stays empty.
library;

import 'markdown_style.dart';
import 'src/rust/api.dart';

/// The first line of `text` worth naming a memo by, capped the way a sticky's derived title
/// is.
///
/// Fence lines are skipped: a memo that opens with ` ```rust ` is about what is inside it,
/// and calling it "```rust" in the list says nothing at all. A heading's hashes go with them,
/// but only inside a bare fence — there `# 회의록` is *drawn* as a heading saying 회의록, so
/// that is the name; anywhere else a hash is a character and stays.
///
/// **Must match `derive_title` in the core's `title.rs`**, so the same memo reads the same on
/// both devices.
String firstLine(String text, {bool markdown = false}) {
  final line = titleLine(text, markdown: markdown);
  // Code points, not grapheme clusters: `chars().take(40)` on the other side counts the
  // same units, and a title that reads one way on the phone and another on the desktop is
  // exactly what this file exists to prevent.
  return String.fromCharCodes(line.runes.take(40));
}

/// The line a title is taken from, as it should read rather than as it was typed.
///
/// The same walk `markdown_style.dart` does over the fences, and it has to stay the same one.
String titleLine(String text, {bool markdown = false}) {
  final fences = Fences(markdown);
  for (final raw in text.split('\n')) {
    final reading = fences.past(raw);
    if (reading == null) continue;
    // Stripped before it is trimmed: a heading starts its line, and `# ` has to still have its
    // space when the hashes are counted.
    final named = (reading == Reading.markdown ? _stripHeading(raw) : raw).trim();
    // A heading with no words names nothing; the line below is asked instead.
    if (named.isNotEmpty) return named;
  }
  return '';
}

/// `# Title` -> `Title`. Anything that is not a heading comes back whole.
String _stripHeading(String line) {
  var hashes = 0;
  while (hashes < line.length && line.codeUnitAt(hashes) == 0x23) {
    hashes++;
  }
  if (hashes == 0 || hashes > 6) return line;
  if (hashes >= line.length || line.codeUnitAt(hashes) != 0x20) return line;
  return line.substring(hashes + 1).trimLeft();
}

/// What a memo's row is headed by. `fallback` is used when there is no writing at all.
String rowTitle(FfiMemo memo, String fallback) =>
    headingFor(memo.title, memo.body, fallback, markdown: memo.markdown);

/// [`rowTitle`] for a memo held as two loose fields, as the editor has it. A title taken from
/// the writing is the whole line, for the row to cut where it runs out of room: stopped at
/// forty letters it ended mid-word with nothing to say so.
String headingFor(String title, String body, String fallback, {bool markdown = false}) {
  // Spaces alone made a row with no name.
  if (title.trim().isNotEmpty && title != firstLine(body, markdown: markdown)) return title;
  final line = titleLine(body, markdown: markdown);
  return line.isEmpty ? fallback : String.fromCharCodes(line.runes.take(200));
}

/// The line under the title: the writing after it, on one line — the same stretch the
/// desktop's list shows beside a title (`preview_of` in its list module).
///
/// Fence lines are left out, being markup rather than writing, and so is the line the title
/// was taken from. It used to be the body as stored, minus the title line: a memo that opened
/// with a fence showed a row of nothing but ``` under its name, because the row draws one line.
String rowPreview(FfiMemo memo) {
  final out = StringBuffer();
  var (rest, code) = _afterTitle(memo);
  for (final raw in rest.split('\n')) {
    final line = raw.trim();
    if (line.isEmpty) continue;
    if (fenceTag(line) case final tag?) {
      code = _pastFence(code, tag, memo.markdown);
      continue;
    }
    // A rule, or what divides a table's header from it.
    if (code != true && line.length > 2 && _onlyMarks.hasMatch(line)) continue;
    if (out.isNotEmpty) out.write(' ');
    out.write(code == true ? line : _plainLine(line)); // nothing in code is markup
    if (out.length >= 80) break;
  }
  return String.fromCharCodes(out.toString().runes.take(80));
}

/// The writing after the line a memo's title was taken from, or all of it when the title is
/// one of its own, and the block it starts in. `after_title` on the desktop.
(String, bool?) _afterTitle(FfiMemo memo) {
  final lines = memo.body.split('\n');
  final at = lines.indexWhere((l) => l.trim().isNotEmpty && fenceTag(l.trim()) == null);
  if (at < 0) return ('', null);
  final named = lines[at].trim().replaceFirst(RegExp(r'^#+'), '').trim();
  final title = memo.title.trim();
  final taken = title.isEmpty ||
      named == title ||
      firstLine(memo.body, markdown: memo.markdown).trim() == title;
  if (!taken) return (memo.body, null);
  bool? code;
  for (final line in lines.take(at)) {
    if (fenceTag(line) case final tag?) code = _pastFence(code, tag, memo.markdown);
  }
  return (lines.sublist(at + 1).join('\n'), code);
}

/// The block after a fence line: true in code, false in a bare fence, whose writing is
/// markdown, and null outside of any.
bool? _pastFence(bool? code, String tag, bool markdown) =>
    code != null ? null : markdown || tag.isNotEmpty;

final RegExp _onlyMarks = RegExp(r'^[|:\- ]+$');

/// What a search result quotes under its title: the match in its words, from the writing
/// after the title. The title's own line only where the match is too far along it to be in
/// sight.
({String before, String match, String after})? resultSnippet(FfiMemo memo, String query) =>
    searchSnippet(_afterTitle(memo).$1, query) ??
    (holds(String.fromCharCodes(rowTitle(memo, '').runes.take(40)), searchNeedle(query))
        ? null
        : searchSnippet(memo.body, query));

/// One line as a preview reads it: a heading's hashes, a list's bullet and the emphasis marks
/// are markup, and in a line of grey text under a title they are noise. `plain_line` on the
/// desktop.
String _plainLine(String line) {
  var plain = line.replaceFirst(RegExp(r'^#+'), '').trimLeft();
  for (final mark in const ['- ', '* ', '+ ', '> ']) {
    if (plain.startsWith(mark)) {
      plain = plain.substring(mark.length);
      break;
    }
  }
  plain = _unwrapDouble(plain.replaceAllMapped(_link, (m) => m[1]!)).replaceAll('`', '');
  return _unwrapEmphasis(_unwrapEmphasis(plain, '*'), '_');
}

/// `**word**` as `word`: a pair around something, so `2**10` keeps its stars. Underscores are
/// read as a pair only at the ends of words. `unwrap_double` on the desktop.
String _unwrapDouble(String line) => line
    .replaceAllMapped(_stars, (m) => m[1]!)
    .replaceAllMapped(_underscores, (m) => m[1]!)
    .replaceAllMapped(_tildes, (m) => m[1]!);

/// `[words](address)`, read as its words: the address is not what a memo says.
final RegExp _link = RegExp(r'\[([^\[\]]+)\]\([^()\s]+\)');
final RegExp _tildes = RegExp(r'~~(?=\S)(.+?)(?<=\S)~~', unicode: true);
final RegExp _stars = RegExp(r'\*\*(?=\S)(.+?)(?<=\S)\*\*', unicode: true);
final RegExp _underscores =
    RegExp(r'(?<![\p{L}\p{N}_])__(?=\S)(.+?)(?<=\S)__(?![\p{L}\p{N}_])', unicode: true);

/// Letters and digits in any script: what a mark next to it is part of rather than wrapping.
final RegExp _wordChar = RegExp(r'[\p{L}\p{N}]', unicode: true);
final RegExp _space = RegExp(r'\s');

/// `*word*` as `word`, for one marker: the single-character emphasis the double-character
/// pass leaves behind, so a preview read "*italic*" beside "bold". Only a pair that wraps
/// something — not after a letter, not before a space, nothing of its kind in between — so
/// `3*4*5` and `snake_case_name` keep their characters. **Same rule as `unwrap_emphasis` in
/// the desktop's list module.**
String _unwrapEmphasis(String line, String mark) {
  final chars = line.runes.map(String.fromCharCode).toList();
  bool word(int i) =>
      i >= 0 && i < chars.length && (chars[i] == mark || _wordChar.hasMatch(chars[i]));
  bool space(int i) => _space.hasMatch(chars[i]);
  final out = StringBuffer();
  var i = 0;
  while (i < chars.length) {
    final opens = chars[i] == mark &&
        !word(i - 1) &&
        i + 1 < chars.length &&
        !space(i + 1) &&
        chars[i + 1] != mark;
    if (opens) {
      final close = chars.indexOf(mark, i + 1);
      if (close > 0 && !space(close - 1) && !word(close + 1)) {
        out.writeAll(chars.sublist(i + 1, close));
        i = close + 1;
        continue;
      }
    }
    out.write(chars[i]);
    i++;
  }
  return out.toString();
}

/// Midnights between two local times. Counted in UTC: the day clocks go forward is 23 hours
/// long, and yesterday came out as today.
int _daysBetween(DateTime from, DateTime to) => DateTime.utc(to.year, to.month, to.day)
    .difference(DateTime.utc(from.year, from.month, from.day))
    .inDays;

/// When a memo was last written, the way a person would say it: "방금", "5분 전", "3시간 전",
/// "어제", then the date, with the year only once it is not this one. The phrasing is the
/// catalog's, shared with the desktop's list (`relative_time` in its list module).
String relativeTime(int millis, FfiStrings s, {DateTime? now}) {
  final t = DateTime.fromMillisecondsSinceEpoch(millis);
  final at = now ?? DateTime.now();
  final secs = at.difference(t).inSeconds;
  final days = _daysBetween(t, at);
  String fill(String template, Map<String, int> values) =>
      values.entries.fold(template, (out, e) => out.replaceAll('{${e.key}}', '${e.value}'));
  if (secs < 60) return s.timeNow;
  if (secs < 3600) return fill(s.timeMinutes, {'n': secs ~/ 60});
  if (days == 0) return fill(s.timeHours, {'n': secs ~/ 3600});
  if (days == 1) return s.timeYesterday;
  if (t.year == at.year) return fill(s.timeDate, {'month': t.month, 'day': t.day});
  return fill(s.timeDateYear, {'year': t.year, 'month': t.month, 'day': t.day});
}

/// When a revision was made: "오늘 13:04", "어제 18:20", "9월 27일 13:04", with the year only
/// once it is not this one — the desktop history window's phrasing (`revision_time`).
String revisionTime(int millis, FfiStrings s, {DateTime? now}) {
  final t = DateTime.fromMillisecondsSinceEpoch(millis);
  final at = now ?? DateTime.now();
  String two(int n) => n.toString().padLeft(2, '0');
  final time = '${two(t.hour)}:${two(t.minute)}';
  final days = _daysBetween(t, at);
  String fill(String template, Map<String, Object> values) =>
      values.entries.fold(template, (out, e) => out.replaceAll('{${e.key}}', '${e.value}'));
  if (days == 0) return fill(s.whenToday, {'time': time});
  if (days == 1) return fill(s.whenYesterday, {'time': time});
  if (t.year == at.year) return fill(s.whenDate, {'month': t.month, 'day': t.day, 'time': time});
  return fill(s.whenDateYear, {'year': t.year, 'month': t.month, 'day': t.day, 'time': time});
}

/// What is looked for when [query] is typed: lower-cased, every run of spaces one.
String searchNeedle(String query) => _oneLine(query).toLowerCase();

String _oneLine(String text) => text.trim().replaceAll(_spaces, ' ');
final RegExp _spaces = RegExp(r'\s+');

/// Whether [text] has [needle], from [searchNeedle], in it. A space in it is any run of them,
/// line breaks too: a snippet shows two lines as one. `holds` on the desktop.
bool holds(String text, String needle) =>
    text.toLowerCase().contains(needle) ||
    needle.contains(' ') && _oneLine(text).toLowerCase().contains(needle);

/// Where in `text` the search `query` was found: a few words before the first match, more
/// after, on one line, with "…" where it was cut — as three parts, so the caller can set the
/// match apart. Null when there is no match. The desktop builds the same stretch
/// (`search_snippet` in its list module).
({String before, String match, String after})? searchSnippet(String text, String query) {
  const before = 12, after = 40;
  final q = searchNeedle(query);
  if (q.isEmpty) return null;
  // Fence lines left out (markup, not writing) and every run of whitespace one space, the
  // same as the desktop's `searchable`: an indented code line opened a gap before the match.
  final flat = text
      .split('\n')
      .where((l) => fenceTag(l) == null)
      .join(' ')
      .split(RegExp(r'\s+'))
      .where((w) => w.isNotEmpty)
      .join(' ');
  // Compared in runes, so a match cannot start or end halfway through a character, each
  // lower-cased by itself: 'İ' becomes two, and the copy no longer lined up with the text.
  final chars = flat.runes.toList();
  final lower = [for (final c in chars) String.fromCharCode(c).toLowerCase().runes.first];
  final want = q.runes.toList();
  var at = -1;
  for (var i = 0; i + want.length <= lower.length; i++) {
    var hit = true;
    for (var j = 0; j < want.length; j++) {
      if (lower[i + j] != want[j]) {
        hit = false;
        break;
      }
    }
    if (hit) {
      at = i;
      break;
    }
  }
  if (at < 0) return null;
  final end = at + want.length;
  // Start at a word, not in one: cut mid-word the snippet read "…ons ship on Friday".
  var from = at - before < 0 ? 0 : at - before;
  if (from > 0) {
    for (var i = from; i < at; i++) {
      if (String.fromCharCode(chars[i]).trim().isEmpty) {
        from = i + 1;
        break;
      }
    }
  }
  final to = end + after > chars.length ? chars.length : end + after;
  String piece(int a, int b) => String.fromCharCodes(chars.sublist(a, b));
  return (
    before: '${from > 0 ? '…' : ''}${piece(from, at).trimLeft()}',
    match: piece(at, end),
    after: '${piece(end, to)}${to < chars.length ? '…' : ''}',
  );
}
