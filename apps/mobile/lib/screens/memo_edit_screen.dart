/// Editing one memo: its title, its body and the photos on it.
library;

import 'dart:async';
import 'dart:math' show max;

import 'package:flutter/material.dart';
import 'package:image_picker/image_picker.dart';

import '../errand.dart';
import '../errors.dart';
import '../host.dart' as host;
import '../links.dart';
import '../markdown_style.dart';
import '../memo_title.dart';
import '../palette.dart';
import '../pending_edits.dart';
import '../src/rust/api.dart';
import '../text_merge.dart';
import '../theme.dart';
import '../ui_util.dart';
import '../widgets/link_taps.dart';
import '../widgets/memo_files.dart';
import '../widgets/note_photo.dart';
import '../widgets/read_view.dart';
import 'history_screen.dart';

/// How many blank lines of [style] a photo needs to stand in, [widthEmMilli] wide or as wide
/// as it is; see [_MemoEditScreenState._rowsFor].
int photoRows(FfiAttachment photo, TextStyle style, TextScaler scaler, [int? widthEmMilli]) {
  final line = heightAsDrawn('X',
      width: double.infinity,
      base: style,
      marker: Colors.transparent,
      codeBackground: Colors.transparent,
      textScaler: scaler);
  final width = (widthEmMilli ?? photo.widthEmMilli) / 1000.0 * (style.fontSize ?? 14.0);
  final ratio =
      (photo.widthPx > 0 && photo.heightPx > 0) ? photo.heightPx / photo.widthPx : 1.0;
  return line <= 0 ? 1 : max(1, (width * ratio / line).ceil());
}

/// Memo editor: title and body, saved on the way out.
class MemoEditScreen extends StatefulWidget {
  const MemoEditScreen({
    super.key,
    required this.strings,
    required this.id,
    required this.title,
    required this.body,
    required this.color,
    this.markdown = false,
    this.pickPhotoOnOpen = false,
    this.isNew = false,
  });

  final FfiStrings strings;
  final String id;
  final String title;
  final String body;

  /// Whether the whole memo is markdown.
  final bool markdown;

  /// Opens the photo picker as soon as the editor is up, for the two ways of starting a
  /// memo that are about a photo rather than about text.
  final bool pickPhotoOnOpen;

  /// The list created this memo for the editor. Left blank, it is discarded on the way out —
  /// also when the way out is the app being left, which never comes back through the list.
  final bool isNew;

  /// Palette key the memo arrived with; the editor wears it the way the desktop's sticky
  /// does, so the same memo looks like the same memo on either device.
  final String color;

  @override
  State<MemoEditScreen> createState() => _MemoEditScreenState();
}

class _MemoEditScreenState extends State<MemoEditScreen> with WidgetsBindingObserver {
  /// The memo being written. Another one than was opened, once that one has been deleted on
  /// another device with words still in the field: they go into a new memo.
  late String _id = widget.id;

  late final TextEditingController _title = TextEditingController(text: widget.title);
  /// The body draws its own markdown as it is typed; the text it holds is the plain string
  /// with every marker still in it, which is what gets saved. See `markdown_style.dart`.
  late final MarkdownEditingController _body = MarkdownEditingController(
    text: widget.body,
    marker: paletteInk(_color).withValues(alpha: 0.45),
    codeBackground: paletteInk(_color).withValues(alpha: 0.10),
    // The blocks are painted whole behind the field (`CodeBlockPainter` in the body's stack).
    blockBackground: false,
    markdown: widget.markdown,
  );
  late String _color = widget.color;
  List<FfiAttachment> _photos = [];
  List<FfiFile> _files = [];

  /// What is known to be in the vault. Not `widget.title`/`widget.body`: those are what the
  /// screen opened with, and opening room for a photo changes the stored note underneath it,
  /// so comparing against them would call a real edit "nothing to save".
  late String _savedTitle = widget.title;
  late String _savedBody = widget.body;
  late String _savedColor = widget.color;

  /// The writing's own scroll, so a photo standing in it travels with the words when the note
  /// is longer than the screen.
  final ScrollController _bodyScrollCtl = ScrollController();
  final FocusNode _bodyFocus = FocusNode();
  final GlobalKey _bodyField = GlobalKey();

  /// The scroll of a memo with a table while it is read; see [ReadView].
  final ScrollController _readScroll = ScrollController();

  /// Writes the note back shortly after typing stops, but **only** while a photo is standing
  /// in it. A photo in the writing is anchored to a line number, and `Vault::upsert` is what
  /// moves that anchor when lines are added above it — so without a save the picture sits at
  /// the line it was put on while the words slide past it, until the screen is left. The
  /// desktop gets this from the debounce it already saves on; the phone otherwise only writes
  /// on the way out, which is why this exists at all rather than being the same timer.
  Timer? _followTimer;
  double get _bodyScroll => _bodyScrollCtl.hasClients ? _bodyScrollCtl.offset : 0;

  /// The style the body is actually set in, filled in on every build. Everything that has to
  /// reason in lines measures with this rather than with a guess at the font.
  TextStyle _bodyStyle = const TextStyle(fontSize: 14);

  /// The first [n] lines of [text], with no trailing newline: exactly the words above a photo.
  String _linesBefore(String text, int n) {
    if (n <= 0) return '';
    var seen = 0;
    for (var i = 0; i < text.length; i++) {
      if (text.codeUnitAt(i) == 0x0a) {
        seen++;
        if (seen == n) return text.substring(0, i);
      }
    }
    return text;
  }

  /// How tall [prefix] is, laid out the way the field lays it out. This is the measurement
  /// the whole arrangement rests on — a wrapped line is two lines on screen and one in the
  /// text, so nothing here counts. See [heightAsDrawn] for what "the way the field does"
  /// takes.
  double _writingHeight(String prefix, double width) => heightAsDrawn(
        prefix,
        width: width,
        base: _bodyStyle,
        marker: _body.marker,
        codeBackground: _body.codeBackground,
        textScaler: MediaQuery.textScalerOf(context),
        markdown: _body.markdown,
      );

  /// Which photo shows its move/resize/detach handles. There is no hovering on a phone, so
  /// a photo has to be tapped before its controls appear; tapping the text puts them away.
  String? _selectedPhoto;

  void _showColor(String color) => setState(() {
        _color = color;
        // The markdown is drawn in the note's own ink, so it follows the paper.
        _body.marker = paletteInk(color).withValues(alpha: 0.45);
        _body.codeBackground = paletteInk(color).withValues(alpha: 0.10);
      });

  /// Writes the new palette key straight through and repaints.
  ///
  /// Not batched into `_save` with the text: the color *is* what the screen looks like, and a
  /// swatch that did nothing until you left would read as a broken button.
  Future<void> _setColor(String color) async {
    _showColor(color);
    try {
      await memoSetColor(id: _id, color: color);
      _savedColor = color;
    } catch (e) {
      if (!mounted) return;
      if (_color == color) _showColor(_savedColor);
      showError(context, e);
    }
  }

  Future<void> _pickColor() async {
    final chosen = await showMenuSheet<String>(
      context,
      (context) => Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(widget.strings.color, style: Theme.of(context).textTheme.labelLarge),
            const SizedBox(height: 4),
            ColorSwatches(
              strings: widget.strings,
              selected: _color,
              onPick: (key) => Navigator.of(context).pop(key),
            ),
          ],
        ),
      ),
    );
    if (chosen != null) await _setColor(chosen);
  }

  /// Saves a moment after typing stops, the way the desktop's sticky does: the editor used to
  /// write only on the way back, so anything that took the app away first took the text too.
  Timer? _autosave;

  /// What `YmemoApp` calls before it takes the vault away; see [PendingEdits].
  late final Future<bool> Function({required bool closing}) _flushHook = _flushBeforeLeaving;

  Future<bool> _flushBeforeLeaving({required bool closing}) async {
    _autosave?.cancel();
    final saved = await _save();
    if (!closing && _mergeWaits) await _onMerged();
    // The same as backing out of a new memo left blank (the list's `_add`), for the way out
    // that never returns to the list.
    if (closing && widget.isNew && _title.text.trim().isEmpty && _body.text.trim().isEmpty) {
      await memoDiscardIfBlank(id: _id);
      _writesSeen = null; // gone, should this screen be written in again
    }
    return saved;
  }

  /// Saves, shows the memo's past, and — if a version was put back — takes the restored text
  /// into the fields, which would otherwise write the pre-restore words straight back.
  Future<void> _openHistory() async {
    if (!await _save() || !mounted) return;
    final restored = await Navigator.of(context).push<bool>(MaterialPageRoute(
      builder: (_) => HistoryScreen(
        strings: widget.strings,
        memoId: _id,
        title: headingFor(_title.text, _body.text, widget.strings.newMemo,
            markdown: _body.markdown),
        color: _color,
        markdown: _body.markdown,
      ),
    ));
    if (restored != true || !mounted) return;
    _writesSeen = null; // the next save looks at what was put back, whatever happens here
    final FfiMemo? memo;
    try {
      memo = (await memoList()).where((m) => m.id == _id).firstOrNull;
    } catch (e) {
      if (mounted) showError(context, e);
      return;
    }
    if (memo == null || !mounted) return;
    _savedTitle = memo.title;
    _savedBody = memo.body;
    _title.text = memo.title;
    _body.text = memo.body;
    _savedColor = memo.color;
    _body.markdown = memo.markdown;
    _showColor(memo.color);
    await _reloadPhotos();
  }

  void _scheduleAutosave() {
    _autosave?.cancel();
    _autosave = Timer(const Duration(milliseconds: 800), () async {
      if (!mounted) return;
      await _save(typed: true);
      if (mounted && _mergeWaits) await _onMerged();
    });
  }

  bool get _typing => _autosave?.isActive ?? false;

  /// A merge came in while typing and is shown once it stops.
  bool _mergeWaits = false;

  @override
  void initState() {
    super.initState();
    PendingEdits.attach(_flushHook);
    vaultMerged.addListener(_onMerged);
    _title.addListener(_scheduleAutosave);
    _body.addListener(_scheduleAutosave);
    WidgetsBinding.instance.addObserver(this);
    _bodyFocus.addListener(() {
      if (!mounted) return;
      setState(() {});
      if (!_bodyFocus.hasFocus) _readFromHere();
    });
    _body.addListener(() {
      if (!_photos.any((p) => p.mode == FfiPhotoMode.inWriting)) return;
      _followTimer?.cancel();
      _followTimer = Timer(const Duration(milliseconds: 700), () async {
        if (!mounted) return;
        await _save(typed: true);
        if (mounted) await _reloadPhotos();
      });
    });
    _reloadPhotos();
    // After the first frame, so the picker's sheet opens over the editor rather than over
    // whatever was still on screen while it was being built.
    if (widget.pickPhotoOnOpen) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _pickSource());
    }
  }

  /// How far the keyboard last reached up, and the wait to see that it is really gone.
  double _keyboard = 0;
  Timer? _keyboardGone;

  /// The keyboard put away is the writing done: links open again and tables are drawn. It is
  /// given a moment, for it also goes while another keyboard is being switched to.
  @override
  void didChangeMetrics() {
    final now = View.of(context).viewInsets.bottom;
    if (now > 0) _keyboardGone?.cancel();
    if (now == 0 && _keyboard > 0) {
      _keyboardGone?.cancel();
      _keyboardGone = Timer(const Duration(milliseconds: 400), () {
        if (mounted && View.of(context).viewInsets.bottom == 0) _bodyFocus.unfocus();
      });
    }
    _keyboard = now;
  }

  /// Shows a memo that is read apart from its field about where the field was.
  void _readFromHere() => WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted || !_readScroll.hasClients) return;
        _readScroll.jumpTo(_bodyScroll.clamp(0, _readScroll.position.maxScrollExtent));
      });

  /// Puts the caret at [offset] and the keyboard up.
  void _writeAt(int offset) {
    _selectedPhoto = null;
    _body.selection = TextSelection.collapsed(offset: offset.clamp(0, _body.text.length));
    _bodyFocus.requestFocus();
  }

  /// Goes where a link leads.
  Future<void> _follow(Target target) async {
    final messenger = ScaffoldMessenger.of(context);
    void say(String text) => messenger
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(text)));
    switch (target) {
      case WebTarget(:final to):
        if (!await host.openUrl(to)) say(widget.strings.linkNotOpened);
      case TagTarget(:final to):
        await _close(result: '#$to');
      case MemoTarget(:final to):
        if (!await _save() || !mounted) return;
        final List<FfiMemo> memos;
        try {
          memos = await memoList();
        } catch (e) {
          if (mounted) showError(context, e);
          return;
        }
        final memo = findMemo(memos, to);
        if (memo == null) return say(widget.strings.memoLinkMissing.replaceAll('{name}', to));
        if (memo.id != _id && mounted) await _openLinked(memo);
    }
  }

  /// Opens another memo over this one; back returns here.
  Future<void> _openLinked(FfiMemo memo) async {
    final messenger = ScaffoldMessenger.of(context);
    _bodyFocus.unfocus();
    final result = await Navigator.of(context).push<String>(MaterialPageRoute(
      builder: (_) => MemoEditScreen(
        strings: widget.strings,
        id: memo.id,
        title: memo.title,
        body: memo.body,
        color: memo.color,
        markdown: memo.markdown,
      ),
    ));
    if (!mounted) return;
    PendingEdits.attach(_flushHook); // the other editor's took its place
    if (result != null && result.startsWith('#')) return _close(result: result);
    if (result != null) {
      try {
        await OtherWrites.run(() => memoDelete(id: result));
        showUndo(messenger, widget.strings.deleted, widget.strings, () async {
          try {
            await OtherWrites.run(memoUndelete);
          } catch (e) {
            messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
          }
        });
      } catch (e) {
        if (mounted) showError(context, e);
      }
    }
    await _onMerged(); // it may have led back to this very memo
  }

  /// Turns the whole memo into markdown, or back.
  Future<void> _toggleMarkdown() async {
    final on = !_body.markdown;
    if (!await _save() || !mounted) return;
    try {
      await memoSetMarkdown(id: _id, markdown: on);
      if (!mounted) return;
      setState(() => _body.markdown = on);
      _writesSeen = null; // a title taken from the writing was taken again
      await OtherWrites.apart(() => _mergeStored());
    } catch (e) {
      if (mounted) showError(context, e);
    }
  }

  /// Every memo, while a link to one is being typed.
  List<FfiMemo>? _linkable;

  /// Names for the `[[` being typed, over the keyboard.
  Widget _suggestions(BuildContext context) {
    final caret = _body.selection;
    final typing = _bodyFocus.hasFocus && caret.isValid && caret.isCollapsed
        ? beingLinked(_body.text, caret.baseOffset)
        : null;
    if (typing == null) {
      _linkable = null;
      return const SizedBox.shrink();
    }
    final memos = _linkable;
    if (memos == null) {
      _linkable = const [];
      memoList().then((all) {
        if (mounted && _linkable != null) setState(() => _linkable = all);
      }).ignore();
      return const SizedBox.shrink();
    }
    final names = suggest(memos, typing.typed, except: _id);
    if (names.isEmpty) return const SizedBox.shrink();
    return SizedBox(
      height: 44,
      child: ListView(
        scrollDirection: Axis.horizontal,
        children: [
          for (final name in names)
            Padding(
              padding: const EdgeInsets.only(right: 6),
              child: ActionChip(
                label: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 220),
                  child: Text(name, maxLines: 1, overflow: TextOverflow.ellipsis),
                ),
                onPressed: () {
                  final link = '[[$name]]';
                  _body.value = TextEditingValue(
                    text: _body.text.replaceRange(typing.start, caret.baseOffset, link),
                    selection: TextSelection.collapsed(offset: typing.start + link.length),
                  );
                },
              ),
            ),
        ],
      ),
    );
  }

  /// Puts a file of any kind on the memo.
  Future<void> _addFile() async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      final picked = await host.pickFile();
      if (picked == null) return;
      await OtherWrites.apart(() async {
        // Deleted on another device while the file was being chosen.
        if (await _mergeStored() == false) await _writeNew(_title.text, _body.text);
        return fileAdd(memoId: _id, name: picked.name, fd: picked.fd);
      });
    } catch (e) {
      debugPrint('could not attach a file: $e');
      messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
      return;
    }
    await _reloadPhotos();
  }

  Future<void> _removeFile(FfiFile file) async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      await OtherWrites.apart(() => fileRemove(id: file.id));
    } catch (e) {
      messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
      return _reloadPhotos();
    }
    await _reloadPhotos();
    showUndo(messenger, widget.strings.fileRemoved, widget.strings, _restoreFile);
  }

  Future<void> _restoreFile() async {
    try {
      await OtherWrites.run(fileRestore);
    } catch (e) {
      if (mounted) {
        showUndo(ScaffoldMessenger.of(context), errorMessage(e), widget.strings, _restoreFile);
      }
      return;
    }
    if (mounted) await _reloadPhotos();
  }

  /// Reads what is on the memo again: its photos and its files.
  Future<void> _reloadPhotos() async {
    try {
      final list = await attachmentList(memoId: _id);
      if (mounted) setState(() => _photos = list);
      final files = await fileList(memoId: _id);
      if (mounted) setState(() => _files = files);
    } catch (e) {
      debugPrint('could not list what is on the memo: $e'); // the vault closed under the editor
    }
  }

  /// Removes a photo and offers it back for a moment, the way a deleted memo is: the history
  /// does not cover photos, so without the offer a stray tap on the ✕ lost the picture.
  ///
  /// Saved first, for the reason [_movePhoto] is: a photo in the writing takes its room with
  /// it, and the room is closed in what the core has stored.
  Future<void> _removePhoto(FfiAttachment photo) async {
    final messenger = ScaffoldMessenger.of(context);
    var removed = false;
    try {
      await _changeBody(() async {
        // Tapped twice, or removed on another device: there is nothing left to take.
        final all = await attachmentList(memoId: _id);
        if (all.every((p) => p.id != photo.id)) return null;
        final body = await attachmentRemove(id: photo.id);
        removed = true;
        return body;
      });
    } catch (e) {
      messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
      return;
    }
    if (_selectedPhoto == photo.id) _selectedPhoto = null;
    await _reloadPhotos();
    if (!removed) return;
    showUndo(messenger, widget.strings.photoRemoved, widget.strings, _restorePhoto);
  }

  Future<void> _restorePhoto() async {
    try {
      // The offer outlives the editor, whose text is out of date by then.
      if (!mounted) {
        await OtherWrites.run(attachmentRestore);
        return;
      }
      await _changeBody(attachmentRestore);
    } catch (e) {
      // Offered again: the core still has the photo, and it is nowhere else.
      if (mounted) {
        showUndo(ScaffoldMessenger.of(context), errorMessage(e), widget.strings, _restorePhoto);
      }
      return;
    }
    await _reloadPhotos();
  }

  /// Runs a [change] the core makes to the stored body — a photo's room opened or closed —
  /// and takes the result into the field, null meaning no change. The field is written first,
  /// and what is typed while it runs is kept rather than overwritten with the answer.
  Future<void> _changeBody(Future<String?> Function() change) => OtherWrites.apart(() async {
        await _mergeStored();
        final title = _title.text;
        final sent = _body.text;
        await memoUpsert(id: _id, title: title, body: sent);
        _savedTitle = title;
        _savedBody = sent;
        final body = await change();
        if (body != null) _takeBody(body);
      });

  /// The stored body is now [body]: puts what changed in it into the field, around whatever
  /// has been typed since the two were last the same.
  void _takeBody(String body) {
    final base = _savedBody;
    _savedBody = body;
    if (!mounted) return;
    final before = _body.text;
    final merged = mergeEdits(base: base, theirs: body, mine: before);
    if (merged == before) return;
    final caret = _body.selection;
    int moved(int offset) => movedCaret(offset, from: before, to: merged);
    // Kept, or the keyboard starts anew: 하 and then ㄴ came out as 하ㄴ.
    final was = _body.value.composing;
    final composing = was.isValid && was.end <= before.length
        ? TextRange(start: moved(was.start), end: moved(was.end))
        : TextRange.empty;
    final kept = composing.isNormalized &&
        composing.isValid &&
        composing.textInside(merged) == was.textInside(before);
    _body.value = TextEditingValue(
      text: merged,
      composing: kept ? composing : TextRange.empty,
      selection: caret.isValid
          ? TextSelection(
              baseOffset: moved(caret.baseOffset), extentOffset: moved(caret.extentOffset))
          : caret,
    );
  }

  /// Takes in what another device wrote to this memo while it was open here: a save writes
  /// the whole text, and would put the old words back over theirs. False when the memo is
  /// gone, deleted on another device; null when [typed] and typing has gone on, so theirs waits.
  Future<bool?> _mergeStored({bool typed = false}) async {
    final writes = OtherWrites.settled;
    if (writes != null && writes == _writesSeen) return true;
    final memo = (await memoList()).where((m) => m.id == _id).firstOrNull;
    if (memo == null) return false;
    if (typed && _typing && (memo.title != _savedTitle || memo.body != _savedBody)) {
      _mergeWaits = true;
      return null;
    }
    if (memo.title != _savedTitle) {
      if (mounted && _title.text == _savedTitle) _title.text = memo.title;
      _savedTitle = memo.title;
    }
    if (memo.body != _savedBody) _takeBody(memo.body);
    if (mounted && memo.markdown != _body.markdown) {
      setState(() => _body.markdown = memo.markdown);
    }
    if (memo.color != _savedColor) {
      if (mounted && _color == _savedColor) _showColor(memo.color);
      _savedColor = memo.color;
    }
    _writesSeen = writes;
    return true;
  }

  /// [OtherWrites.settled] when the stored memo was last read; none until the first save.
  int? _writesSeen;

  /// A merge has just run: shows what it brought, the words and the photos. Not under the
  /// typing: a letter on its way from the keyboard as the field is rewritten was lost.
  Future<void> _onMerged() async {
    _writesSeen = null;
    _mergeWaits = _typing;
    if (_mergeWaits) return;
    try {
      await OtherWrites.apart(() => _mergeStored(typed: true));
    } catch (e) {
      debugPrint('could not take in the merge: $e'); // the vault closed under the editor
      return;
    }
    if (mounted) await _reloadPhotos();
  }

  /// Moves a photo into the writing at the caret, or takes it back out.
  ///
  /// The memo is written **first** (see [_changeBody]): the gap would otherwise be cut into
  /// an older version of the note and overwritten by the newer one on the way out.
  Future<void> _movePhoto(FfiAttachment photo, {required bool intoWriting}) async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      final afterLine = _caretLine();
      final rows = _rowsFor(photo);
      await _changeBody(() => intoWriting
          ? attachmentPlaceInWriting(id: photo.id, afterLine: afterLine, rows: rows)
          : attachmentTakeOutOfWriting(id: photo.id));
    } catch (e) {
      messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
      return;
    }
    await _reloadPhotos();
  }

  /// Makes a photo in the writing [width] wide, and its room as tall as it is then: a larger
  /// one would otherwise cover the words under it.
  Future<void> _resizePhoto(FfiAttachment photo, int width) async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      final was = _rowsFor(photo);
      final now = _rowsFor(photo, width);
      await _changeBody(() async {
        final all = await attachmentList(memoId: _id);
        final at = all.where((p) => p.id == photo.id).firstOrNull;
        if (at == null) return null;
        await attachmentSetLayout(
            id: at.id, xPermille: at.xPermille, yPermille: at.yPermille, widthEmMilli: width);
        final others = [
          for (final p in all)
            if (p.id != at.id && p.mode == FfiPhotoMode.inWriting) p.anchorLine
        ];
        // Two on one line: whose blank lines they are cannot be told.
        if (now == was || others.contains(at.anchorLine)) return null;
        final next = others.where((line) => line > at.anchorLine).fold<int?>(
            null, (least, line) => least == null || line < least ? line : least);
        final have = blankLinesAt(_savedBody, at.anchorLine,
            next == null ? null : next - at.anchorLine);
        final rows = max(have + now - was, now);
        if (rows == have) return null;
        return attachmentPlaceInWriting(id: at.id, afterLine: at.anchorLine, rows: rows);
      });
    } catch (e) {
      messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
    }
    await _reloadPhotos();
  }

  /// Which line a picture goes on: **its own line, under whatever the caret sits after.**
  ///
  /// With the caret at the end of a line that is the line below it — somebody who has just
  /// written a line and reached for a picture wants it under what they wrote. With the caret
  /// at the start of one, which is where return leaves it, that is the line itself, so the
  /// empty line just made becomes the room instead of a blank line above the room. The end of
  /// the note when the caret has never been in it, which is where someone who has pointed at
  /// nothing would expect a picture to land. Matches `line_for_caret` on the desktop.
  int _caretLine() {
    final text = _body.text;
    final caret = _body.selection.baseOffset;
    final at = (caret < 0 || caret > text.length) ? text.length : caret;
    final breaks = '\n'.allMatches(text.substring(0, at)).length;
    final atLineStart = at == 0 || text.codeUnitAt(at - 1) == 0x0a;
    return atLineStart ? breaks : breaks + 1;
  }

  /// How many blank lines a photo needs to stand in, at this screen's line height. Rounded up:
  /// a line of writing peeping out from under a picture reads as a bug where a sliver of blank
  /// paper reads as spacing.
  int _rowsFor(FfiAttachment photo, [int? widthEmMilli]) =>
      photoRows(photo, _bodyStyle, MediaQuery.textScalerOf(context), widthEmMilli);

  /// Picks one photo from the gallery or camera.
  ///
  /// The original goes to the core (see [sharedPicture]) — resizing is deliberately not done —
  /// but the **original pixel size is measured here**, because the core has no image decoder and
  /// that size sets the display aspect ratio.
  Future<void> _addPhoto(ImageSource source) async {
    final messenger = ScaffoldMessenger.of(context);
    final FfiAttachment added;
    final XFile? picked;
    try {
      picked = await Errand.run(() => ImagePicker().pickImage(source: source));
    } catch (e) {
      // A camera the app may not use, or none at all. Without this the button did nothing
      // and said nothing; the scanner says the same in the same words.
      debugPrint('could not pick a photo: $e');
      messenger.showSnackBar(SnackBar(
          content: Text(source == ImageSource.camera ? widget.strings.cameraError : errorMessage(e))));
      return;
    }
    if (picked == null) return;
    try {
      final photo =
          await sharedPicture(await picked.readAsBytes(), picked.name, picked.mimeType ?? '');
      final size = await decodeImageSize(photo.bytes);
      added = await OtherWrites.apart(() async {
        // Deleted on another device while the picture was being taken.
        if (await _mergeStored() == false) await _writeNew(_title.text, _body.text);
        return attachmentAdd(
          memoId: _id,
          data: photo.bytes,
          name: photo.name,
          mime: photo.mime,
          widthPx: size?.width.toInt() ?? 0,
          heightPx: size?.height.toInt() ?? 0,
        );
      });
    } catch (e) {
      // Storage the vault cannot be written to: the core's message says which.
      messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
      return;
    }
    if (!mounted) return;
    if (_body.text.trim().isEmpty) {
      await _reloadPhotos();
    } else {
      // Among the words, at the caret or the end: lying on top it covered the first lines.
      final atEnd = _caretLine() > '\n'.allMatches(_body.text).length;
      await _movePhoto(added, intoWriting: true);
      if (atEnd) _showEnd();
    }
    // Select the new one: moving or resizing it is the next thing anyone does.
    if (mounted) setState(() => _selectedPhoto = added.id);
  }

  /// Scrolls to the foot of the writing once what was added to it has been laid out.
  void _showEnd() => WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted || !_bodyScrollCtl.hasClients) return;
        _bodyScrollCtl.animateTo(_bodyScrollCtl.position.maxScrollExtent,
            duration: const Duration(milliseconds: 200), curve: Curves.easeOut);
      });

  Future<void> _pickSource() async {
    // No source is a file; backing out says nothing.
    final picked = await showMenuSheet<({ImageSource? source})>(
      context,
      (context) => Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          ListTile(
            leading: const Icon(Icons.photo_library),
            title: Text(widget.strings.photoGallery),
            onTap: () => Navigator.pop(context, (source: ImageSource.gallery)),
          ),
          ListTile(
            leading: const Icon(Icons.photo_camera),
            title: Text(widget.strings.photoCamera),
            onTap: () => Navigator.pop(context, (source: ImageSource.camera)),
          ),
          ListTile(
            leading: const Icon(Icons.attach_file),
            title: Text(widget.strings.attachFile),
            onTap: () => Navigator.pop(context, (source: null)),
          ),
        ],
      ),
    );
    if (picked == null) return;
    final source = picked.source;
    source == null ? await _addFile() : await _addPhoto(source);
  }

  @override
  void dispose() {
    PendingEdits.detach(_flushHook);
    vaultMerged.removeListener(_onMerged);
    _autosave?.cancel();
    _followTimer?.cancel();
    _keyboardGone?.cancel();
    WidgetsBinding.instance.removeObserver(this);
    _readScroll.dispose();
    _title.dispose();
    _body.dispose();
    _bodyScrollCtl.dispose();
    _bodyFocus.dispose();
    super.dispose();
  }

  /// Whether the memo is safely in the vault; leaving the screen on a false loses what is typed.
  /// What is written is read **before** the await and recorded as saved, or letters typed while
  /// it was in flight are lost. [typed]: typing asked, and leaves the field to a newer save.
  Future<bool> _save({bool typed = false}) {
    final messenger = ScaffoldMessenger.of(context);
    return OtherWrites.apart(() => _write(messenger, typed));
  }

  Future<bool> _write(ScaffoldMessengerState messenger, bool typed) async {
    if (_title.text == _savedTitle && _body.text == _savedBody) return true;
    try {
      final exists = await _mergeStored(typed: typed);
      if (exists == null) return false;
      final title = _title.text;
      final body = _body.text;
      if (exists) {
        await memoUpsert(id: _id, title: title, body: body);
      } else {
        await _writeNew(title, body);
      }
      _savedTitle = title;
      _savedBody = body;
      return true;
    } catch (e) {
      _writesSeen = null;
      messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
      return false;
    }
  }

  /// Puts what is written here into a memo of its own: the one it was in has been deleted.
  Future<void> _writeNew(String title, String body) async {
    _id = await memoUpsert(title: title, body: body);
    _savedTitle = title;
    _savedBody = body;
    await memoSetColor(id: _id, color: _color);
    if (_body.markdown) await memoSetMarkdown(id: _id, markdown: true);
    _savedColor = _color;
  }

  bool _closing = false;

  /// Saves and leaves, staying put when the save failed — except to [delete] the memo, for
  /// which it pops with the memo's id. [result] is a `#tag` for the list to show. Only once: a second press of back while the first was
  /// still saving took the list with it, and so did a lock that had closed the editor.
  Future<void> _close({bool delete = false, String? result}) async {
    if (_closing) return;
    _closing = true;
    final navigator = Navigator.of(context);
    final route = ModalRoute.of(context);
    _autosave?.cancel();
    _followTimer?.cancel();
    final saved = await _save();
    if ((saved || delete) && (route?.isCurrent ?? false)) {
      navigator.pop(delete ? _id : result);
    } else {
      _closing = false;
    }
  }

  @override
  Widget build(BuildContext context) => PaperTheme(builder: _page);

  Widget _page(BuildContext context) {
    final base = Theme.of(context);
    final ink = paletteInk(_color);
    // What the body is really set in, for the measuring above.
    _bodyStyle = base.textTheme.bodyLarge ?? const TextStyle(fontSize: 16);
    // With the keyboard up on a phone held sideways the title took all the room there was and
    // the body had none: what was being written could not be seen. It steps aside meanwhile.
    final screen = MediaQuery.of(context);
    final room = screen.size.height - screen.padding.top - kToolbarHeight - screen.viewInsets.bottom;
    final hideTitle = _bodyFocus.hasFocus && screen.viewInsets.bottom > 0 && room < 200;
    // Focus underlines, labels and the caret all come from `colorScheme.primary`, which is
    // the app's yellow accent — the one thing left on a blue or purple sticky that does not
    // belong to it. Swapped for the palette's own ink, for this screen only.
    final sticky = base.copyWith(
      colorScheme: base.colorScheme.copyWith(primary: ink),
      textSelectionTheme: TextSelectionThemeData(
        cursorColor: ink,
        selectionHandleColor: ink,
        selectionColor: ink.withValues(alpha: 0.3),
      ),
    );
    final writing = _bodyFocus.hasFocus;
    final tables =
        writing ? const <MemoTable>[] : tablesIn(_body.text, markdown: _body.markdown);
    // A picture whose room is gone from under a table has no place among the pieces.
    final astray = tables.isNotEmpty &&
        _photos.any((p) =>
            p.mode == FfiPhotoMode.inWriting &&
            tables.any((t) {
              final at = _linesBefore(_body.text, p.anchorLine).length + 1;
              return p.anchorLine > 0 ? at >= t.start && at <= t.end : t.start == 0;
            }));
    final reading = tables.isNotEmpty && !astray;
    return Theme(
      data: sticky,
      child: PopScope(
      // Going back saves. There is a save button too, but saving never requires it.
      //
      // `canPop: false` and pop by hand **after** saving. With the default the route is
      // gone and the controllers disposed before this callback runs, so reading `_title.text`
      // throws "used after being disposed" and the save fails silently — a real bug seen on
      // the emulator, where going back lost the edit.
      canPop: false,
      onPopInvokedWithResult: (didPop, _) async {
        if (!didPop) await _close();
      },
      child: Scaffold(
        backgroundColor: paletteBg(_color),
        appBar: AppBar(
          // The bar is the paper: one sheet from the top of the screen down, with the title
          // written large on it below rather than printed in a coloured strip above it. The
          // note's colour is carried by the paper and by the chip that changes it.
          backgroundColor: paletteBg(_color),
          surfaceTintColor: Colors.transparent,
          scrolledUnderElevation: 0,
          foregroundColor: ink,
          actions: [
            IconButton(
              tooltip: widget.strings.color,
              onPressed: _pickColor,
              icon: Container(
                width: 22,
                height: 22,
                decoration: BoxDecoration(
                  color: paletteSwatch(_color),
                  shape: BoxShape.circle,
                  border: Border.all(color: ink.withValues(alpha: 0.6), width: 1.5),
                ),
              ),
            ),
            IconButton(
              icon: const Icon(Icons.attach_file),
              tooltip: widget.strings.addAttachment,
              onPressed: _pickSource,
            ),
            IconButton(
              icon: const Icon(Icons.check),
              tooltip: widget.strings.save,
              onPressed: _close,
            ),
            // The memo's past and its deletion, which were only reachable from the list's
            // long press — somewhere nobody looks from inside a memo.
            PopupMenuButton<String>(
              onSelected: (action) async {
                if (action == 'markdown') {
                  await _toggleMarkdown();
                } else if (action == 'history') {
                  await _openHistory();
                } else if (action == 'share') {
                  // What is on screen, not what was last saved: the words being looked at.
                  await host.shareText(title: _title.text.trim(), text: _body.text);
                } else if (action == 'delete') {
                  await _close(delete: true);
                }
              },
              // Icons, and delete in red, like the list's long-press sheet for the same memo.
              itemBuilder: (context) {
                final danger = Theme.of(context).colorScheme.error;
                return [
                  PopupMenuItem(
                    value: 'markdown',
                    child: ListTile(
                      contentPadding: EdgeInsets.zero,
                      leading: Icon(
                          _body.markdown ? Icons.check_box : Icons.check_box_outline_blank),
                      title: Text(widget.strings.wholeMarkdown),
                    ),
                  ),
                  PopupMenuItem(
                    value: 'share',
                    child: ListTile(
                      contentPadding: EdgeInsets.zero,
                      leading: const Icon(Icons.share_outlined),
                      title: Text(widget.strings.share),
                    ),
                  ),
                  PopupMenuItem(
                    value: 'history',
                    child: ListTile(
                      contentPadding: EdgeInsets.zero,
                      leading: const Icon(Icons.history),
                      title: Text(widget.strings.history),
                    ),
                  ),
                  PopupMenuItem(
                    value: 'delete',
                    child: ListTile(
                      contentPadding: EdgeInsets.zero,
                      leading: Icon(Icons.delete_outline, color: danger),
                      title: Text(widget.strings.delete, style: TextStyle(color: danger)),
                    ),
                  ),
                ];
              },
            ),
          ],
        ),
        body: Padding(
          padding: pagePadding(context,
              side: 20, top: 4, bottom: hideTitle ? 4 : 16, width: double.infinity),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // The title, written large on the paper — not a labelled, underlined field,
              // which made a note look like a form to fill in.
              Offstage(
                offstage: hideTitle,
                child: TextField(
                  controller: _title,
                  style: base.textTheme.headlineSmall
                      ?.copyWith(fontWeight: FontWeight.w700, color: const Color(0xFF2B2B22)),
                  decoration: InputDecoration(
                    hintText: widget.strings.titleHint,
                    hintStyle: base.textTheme.headlineSmall?.copyWith(
                        fontWeight: FontWeight.w700, color: ink.withValues(alpha: 0.35)),
                    filled: false,
                    border: InputBorder.none,
                    contentPadding: EdgeInsets.zero,
                  ),
                  textInputAction: TextInputAction.next,
                  // A memo that has not been written yet opens ready to be written in — the
                  // keyboard used to need a tap of its own before a new note could be started.
                  // Only a new one: on an existing memo the keyboard would cover half of what
                  // the user came back to read, and not when the photo picker is about to open
                  // over the top of it.
                  autofocus: widget.isNew &&
                      widget.title.isEmpty &&
                      widget.body.isEmpty &&
                      !widget.pickPhotoOnOpen,
                ),
              ),
              SizedBox(height: hideTitle ? 0 : 12),
              // The note itself: text underneath, photos lying on top of it wherever they
              // were dropped. One surface rather than a column of text followed by a column
              // of pictures — the same arrangement as the desktop sticky, and the position
              // each photo is given here travels to it.
              Expanded(
                child: LayoutBuilder(
                  builder: (context, box) {
                    final baseFont = DefaultTextStyle.of(context).style.fontSize ?? 14.0;
                    final floating = _photos
                        .where((p) => p.mode == FfiPhotoMode.float)
                        .toList();
                    final flowing =
                        _photos.where((p) => p.mode == FfiPhotoMode.flow).toList();
                    final inWriting = _photos
                        .where((p) => p.mode == FfiPhotoMode.inWriting)
                        .toList();
                    // The writing, and under it the photos that asked not to be written
                    // over. A column rather than one surface, because that *is* the
                    // difference between the two modes: what is in this column cannot have
                    // text behind it. Same arrangement as the desktop sticky.
                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Expanded(
                          child: LayoutBuilder(
                            builder: (context, area) {
                              final canvas = Size(area.maxWidth, area.maxHeight);
                              NotePhoto standing(FfiAttachment photo, double top,
                                      ScrollController scroll) =>
                                  NotePhoto(
                                    key: ValueKey(photo.id),
                                    strings: widget.strings,
                                    attachment: photo,
                                    inWriting: true,
                                    placeAt: top,
                                    scroll: scroll,
                                    canvas: canvas,
                                    baseFont: baseFont,
                                    ink: ink,
                                    selected: _selectedPhoto == photo.id,
                                    onSelect: () => setState(() => _selectedPhoto = photo.id),
                                    onChanged: _reloadPhotos,
                                    onRemove: () => _removePhoto(photo),
                                    onMove: (into) => _movePhoto(photo, intoWriting: into),
                                    onResize: (width) => _resizePhoto(photo, width),
                                  );
                              return Stack(
                                children: [
                                  if (reading)
                                    Positioned.fill(
                                      child: ReadView(
                                        text: _body.text,
                                        tables: tables,
                                        controller: _body,
                                        style: _bodyStyle,
                                        photos: inWriting,
                                        photo: (p) => standing(p, 0, _readScroll),
                                        scroll: _readScroll,
                                        onLink: _follow,
                                        onWrite: _writeAt,
                                      ),
                                    ),
                                  // Each code block's background, the width of the field,
                                  // under it and scrolled with it. On the text itself it
                                  // stopped at the end of every line's letters. Typing
                                  // rebuilds only this, or it stayed where a block had been.
                                  if (!reading)
                                  Positioned.fill(
                                    child: ListenableBuilder(
                                      listenable: _body,
                                      builder: (context, _) => CustomPaint(
                                        painter: CodeBlockPainter(
                                          source: _body.text,
                                          text: _body.markdown || _body.text.contains('```')
                                              ? _body.buildTextSpan(
                                                  context: context,
                                                  style: _bodyStyle,
                                                  withComposing: false,
                                                )
                                              : const TextSpan(),
                                          textScaler: MediaQuery.textScalerOf(context),
                                          color: _body.codeBackground,
                                          line: _body.marker,
                                          markdown: _body.markdown,
                                          scroll: _bodyScrollCtl,
                                        ),
                                      ),
                                    ),
                                  ),
                                  Positioned.fill(
                                    child: Offstage(
                                      offstage: reading,
                                      child: TextField(
                                      key: _bodyField,
                                      controller: _body,
                                      scrollController: _bodyScrollCtl,
                                      focusNode: _bodyFocus,
                                      style: _bodyStyle,
                                      decoration: InputDecoration(
                                        // No padding of its own: a photo standing in the
                                        // writing is placed at a height measured from the
                                        // top of the text, so the text has to start there.
                                        contentPadding: EdgeInsets.zero,
                                        hintText: widget.strings.bodyHint,
                                        // The hint is also the only place the app says what
                                        // ``` does, so it has room to say it.
                                        hintMaxLines: 5,
                                        filled: false,
                                        border: InputBorder.none,
                                      ),
                                      maxLines: null,
                                      expands: true,
                                      textAlignVertical: TextAlignVertical.top,
                                      // Writing puts the photo handles away; they would
                                      // otherwise sit over the line being typed.
                                      onTap: () =>
                                          setState(() => _selectedPhoto = null),
                                    ),
                                    ),
                                  ),
                                  // Not while writing, when a tap puts the caret.
                                  if (!writing && !reading)
                                    Positioned.fill(
                                      child: LinkTaps(
                                        field: _bodyField,
                                        linksOf: () =>
                                            links(_body.text, markdown: _body.markdown),
                                        onLink: _follow,
                                      ),
                                    ),
                                  // Standing **in** the writing: drawn at the height of the
                                  // words above it, measured with the very style the field
                                  // sets them in. Counting lines would be wrong — a line that
                                  // wrapped is one line in the text and two on the screen —
                                  // and the scroll offset keeps the picture with its words
                                  // once the note is longer than the screen.
                                  for (final (photo, top) in [
                                    if (!reading)
                                    for (final photo in inWriting)
                                      (
                                        photo,
                                        _writingHeight(
                                          _linesBefore(_body.text, photo.anchorLine),
                                          canvas.width,
                                        )
                                      )
                                  ])
                                    // Measured once, then only moved while the text scrolls:
                                    // measuring on every frame made a long memo stutter.
                                    ListenableBuilder(
                                      key: ValueKey(photo.id),
                                      listenable: _bodyScrollCtl,
                                      builder: (context, _) =>
                                          standing(photo, top - _bodyScroll, _bodyScrollCtl),
                                    ),
                                  for (final photo in floating)
                                    NotePhoto(
                                      key: ValueKey(photo.id),
                                      strings: widget.strings,
                                      attachment: photo,
                                      canvas: canvas,
                                      baseFont: baseFont,
                                      ink: ink,
                                      selected: _selectedPhoto == photo.id,
                                      onSelect: () =>
                                          setState(() => _selectedPhoto = photo.id),
                                      onChanged: _reloadPhotos,
                                      onRemove: () => _removePhoto(photo),
                                      onMove: (into) =>
                                          _movePhoto(photo, intoWriting: into),
                                    ),
                                ],
                              );
                            },
                          ),
                        ),
                        ListenableBuilder(
                          listenable: _body,
                          builder: (context, _) => _suggestions(context),
                        ),
                        // As the title does, the files step aside where writing needs the room.
                        if (_files.isNotEmpty && !hideTitle)
                          ConstrainedBox(
                            constraints: BoxConstraints(maxHeight: max(54, box.maxHeight * 0.3)),
                            child: MemoFiles(
                              strings: widget.strings,
                              files: _files,
                              ink: ink,
                              onRemove: _removeFile,
                            ),
                          ),
                        // The band never takes more than half the note, and scrolls inside
                        // what it is given. Without the cap it took its full height first and
                        // the writing lived on the remainder — so with the keyboard up, which
                        // is most of the time on a phone, a photo from a phone camera left no
                        // room to type in at all. Reported, and the reason for the cap on a
                        // floating photo in `NotePhoto` too.
                        if (flowing.isNotEmpty)
                          ConstrainedBox(
                            constraints:
                                BoxConstraints(maxHeight: box.maxHeight * 0.5),
                            child: SingleChildScrollView(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                for (final photo in flowing)
                                  NotePhoto(
                                    key: ValueKey(photo.id),
                                    strings: widget.strings,
                                    attachment: photo,
                                    flow: true,
                                    // The band is as wide as the note; the width the core
                                    // stores is what caps the picture inside it.
                                    canvas: Size(box.maxWidth, box.maxHeight),
                                    baseFont: baseFont,
                                    ink: ink,
                                    selected: _selectedPhoto == photo.id,
                                    onSelect: () =>
                                        setState(() => _selectedPhoto = photo.id),
                                    onChanged: _reloadPhotos,
                                    onRemove: () => _removePhoto(photo),
                                    onMove: (into) =>
                                        _movePhoto(photo, intoWriting: into),
                                  ),
                              ],
                            ),
                          ),
                          ),
                      ],
                    );
                  },
                ),
              ),
            ],
          ),
        ),
      ),
      ),
    );
  }
}
