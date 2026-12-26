// The home-screen widgets' half of the app: what gets published for them to draw, and what
// they ask the app to do when one is tapped.
//
// A widget is drawn by the launcher, in the launcher's process, at moments this app has no
// say in — while it is closed, while it is locked, seconds after a reboot. So it cannot ask
// the vault anything (that needs the master key) and it must not read `ymemo.db` either:
// `Vault::rebuild()` clears that cache and re-materializes it on every merge, and a widget
// reading it mid-rebuild would show an empty list. What it reads instead is the snapshot
// published from here, which is a **copy** of some memo text living outside the vault —
// truncated to a preview, in the app's private directory, never synced, excluded from
// backup, and emptied the moment the vault closes. SECURITY.md says the same thing about
// the plaintext cache it sits next to.
//
// The Android side is `android/app/src/main/kotlin/dev/ymemo/ymemo_mobile/widget/`.

import 'dart:convert';

import 'package:flutter/widgets.dart';

import 'host.dart' as host;
import 'memo_title.dart';
import 'src/rust/api.dart';

/// What a tapped widget, or a launcher shortcut, asked the app to do.
enum WidgetAction { newMemo, newPhotoMemo, openList, openMemo, openFolder, share }

/// One request, with the memo or folder id for the two actions that name one.
class WidgetRequest {
  const WidgetRequest(
    this.action, [
    this.id = '',
    this.text = '',
    this.subject = '',
    this.file = '',
    this.mime = '',
  ]);

  final WidgetAction action;
  final String id;

  /// What another app shared, for [WidgetAction.share]: its text and subject, and a picture
  /// the host copied into the app's cache (`ShareActivity.kt`) — to be attached and deleted.
  final String text;
  final String subject;
  final String file;
  final String mime;

  /// The names the Kotlin side sends; they are also the constants in `widget/Launch.kt`.
  static const _actions = {
    'new_memo': WidgetAction.newMemo,
    'new_photo_memo': WidgetAction.newPhotoMemo,
    'open_list': WidgetAction.openList,
    'open_memo': WidgetAction.openMemo,
    'open_folder': WidgetAction.openFolder,
    'share': WidgetAction.share,
  };

  /// Null for anything unrecognised. A PendingIntent outlives the install that created it,
  /// so an action this version has never heard of is a real possibility and doing nothing
  /// is the right answer to it.
  static WidgetRequest? parse(Map<Object?, Object?>? raw) {
    final action = _actions[raw?['action']];
    if (action == null) return null;
    String field(String key) => raw?[key] as String? ?? '';
    return WidgetRequest(action, field('id'), field('text'), field('subject'), field('file'),
        field('mime'));
  }
}

/// The request waiting for a screen that can carry it out.
///
/// It waits here rather than being handled where it arrives because a widget can be tapped
/// while the vault is locked: the request then sits through the password screen instead of
/// being dropped, and the memo opens once there is a vault to open it from.
final pendingWidgetRequest = ValueNotifier<WidgetRequest?>(null);

/// Shares a later request came in on top of. Dropping one would lose what was shared.
final _earlierShares = <WidgetRequest>[];

void shareLater(WidgetRequest share) => _earlierShares.add(share);

List<WidgetRequest> takeEarlierShares() {
  final shares = [..._earlierShares];
  _earlierShares.clear();
  return shares;
}

void _receive(WidgetRequest? request) {
  if (request == null) return;
  final waiting = pendingWidgetRequest.value;
  if (waiting?.action == WidgetAction.share) _earlierShares.add(waiting!);
  pendingWidgetRequest.value = request;
}

/// Starts listening for widget taps, and picks up the one that launched the app if there
/// was one. Called once, before anything is drawn.
Future<void> startWidgetRequests() async {
  host.onWidgetAction((raw) => _receive(WidgetRequest.parse(raw)));
  _receive(WidgetRequest.parse(await host.takeWidgetAction()));
}

/// How much of a body is published, in code points. Enough to fill a sticky widget at any
/// size a launcher offers, and short enough that the snapshot is not a second copy of the
/// vault.
const _previewLength = 400;

/// How many memos are published, besides the ones a widget is set to. A home screen is not an
/// archive.
const _memoLimit = 100;

/// The last snapshot handed over, so the 15s merge timer does not redraw every widget on
/// the home screen every 15 seconds to show it exactly what it is already showing.
String? _published;

/// Which publish is the newest. One that was still reading memos when the vault was closed
/// would otherwise put them back on the home screen after [hideWidgets] took them off.
int _serial = 0;

/// Publishes what the widgets draw. Called after anything that changes a memo or folder.
///
/// A list widget left at its default is deliberately not the app's root screen. That screen
/// shows the top level only, which on a home screen would hide every memo ever filed in a
/// folder; a widget is a shortcut surface, so it gets the folders to go into and then every
/// memo, most recently edited first.
///
/// **Every** folder is published, not only the top-level ones, and each memo says which
/// folder it is in — so a list widget can be set to one folder instead
/// (`ListConfigureActivity`). The default view still draws the top level, by filtering on
/// `parent` over there; publishing the whole tree only makes the choice available.
///
/// [memos] is every memo, for a caller that has just read them.
Future<void> publishWidgets([List<FfiMemo>? memos]) async {
  final serial = ++_serial;
  try {
    // Two calls, not one per folder: `groupList` is every folder, and `groupChildren('')` is
    // the top level **as the core resolves it** — a folder whose parent was deleted on
    // another device, or whose ancestry loops, surfaces there rather than nowhere. Keeping
    // the core's answer for that one question is why both are asked.
    final all = await groupList();
    final atRoot = {for (final folder in await groupChildren(parentId: '')) folder.id};
    final known = {for (final folder in all) folder.id};
    // The list comes in the order it was arranged in, which a widget set to a folder keeps;
    // the others show what was edited last.
    memos ??= await memoList();
    final order = {for (final (i, memo) in memos.indexed) memo.id: i};
    memos = [...memos]..sort((a, b) => b.updatedAt.compareTo(a.updatedAt));
    final name = await vaultName();
    final pinned = await host.widgetPinned();
    Set<Object?> ids(String kind) => {...?(pinned?[kind] as List<Object?>?)};
    final picked = ids('memos'), folders = ids('folders');
    // What the snapshot calls the memo's folder: one whose folder is gone is at the top level,
    // which is where the app's own folder screen puts it. Anything else reads as data loss.
    String parentOf(FfiMemo memo) => known.contains(memo.groupId) ? memo.groupId : '';
    if (serial != _serial) return; // a newer one is on its way, or the vault was closed
    await _publish(jsonEncode({
      'vault': name,
      'hidden': false,
      'lang': widgetLang,
      'folders': [
        for (final folder in all)
          {
            'id': folder.id,
            'title': folder.name,
            'preview': '',
            'color': folder.color,
            'parent': atRoot.contains(folder.id) ? '' : folder.parentId,
          },
      ],
      'memos': [
        for (final (i, memo) in memos.indexed)
          if (i < _memoLimit || picked.contains(memo.id) || folders.contains(parentOf(memo)))
          {
            'id': memo.id,
            // The same title fallback the list uses, so an untitled memo has a name here
            // instead of "(untitled)".
            'title': rowTitle(memo, ''),
            // Two readings of the same body, because the two widgets want different things.
            // `preview` is the whole note, which is what the sticky writes on its paper — a
            // one-line memo would otherwise leave it blank. `line` is what the app's own
            // list puts under the title, the body minus the part the title already shows,
            // so a row does not say the same words twice.
            'preview': _preview(memo.body),
            'line': _preview(rowPreview(memo)),
            'color': memo.color,
            'parent': parentOf(memo),
            'order': order[memo.id],
          },
      ],
    }));
    _publishedPins = jsonEncode(pinned);
  } catch (e) {
    // The vault closing under a reload is the ordinary way here; a home screen that keeps
    // showing what it showed a second ago is not worth interrupting anyone over.
    debugPrint('could not publish the widget snapshot: $e');
  }
}

/// What the widgets were set to at the last publish that went through.
String? _publishedPins;

/// For when nothing in the vault moved: publishes only if a widget was set to another memo or
/// folder, or the last publish failed.
Future<void> publishIfPinsChanged() async {
  if (jsonEncode(await host.widgetPinned()) != _publishedPins) await publishWidgets();
}

/// Empties the widgets, because the vault has been closed.
///
/// Locking that left a page of memo text on the home screen would be no lock at all — the
/// same reasoning as `FLAG_SECURE` on the app-switcher thumbnail. It is unconditional:
/// closing the vault is the only thing that gets here, whether it was the lock button or the
/// app being left with "lock when the app is left" on.
Future<void> hideWidgets() {
  _serial++;
  _publishedPins = null;
  return _publish(jsonEncode({'hidden': true, 'lang': widgetLang}));
}

/// The language the app was set to in its own settings — `ko`, `en`, or `auto` for the
/// system's. Carried in every snapshot so the widgets and their settings screens speak it
/// too: Android reads their strings in the **system** language, and a phone set to English
/// with Ymemo set to Korean put English widgets beside a Korean app. Set by `main.dart`
/// whenever the language is applied.
String widgetLang = 'auto';

Future<void> _publish(String snapshot) async {
  if (snapshot == _published) return;
  _published = snapshot;
  await host.widgetPublish(snapshot);
}

/// Cut by code point, never mid-character: `substring` would happily halve an emoji.
String _preview(String body) {
  final runes = body.runes.toList();
  if (runes.length <= _previewLength) return body;
  return '${String.fromCharCodes(runes.take(_previewLength))}…';
}
