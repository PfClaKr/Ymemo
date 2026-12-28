// The few things the Android host does that Dart cannot.
//
// One channel, one place. Each call is an optimisation or a platform detail the app can live
// without, so a missing implementation is treated as "not available" rather than an error —
// that is also what keeps the same Dart running on a platform with no host side at all.

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'errand.dart';

const _channel = MethodChannel('dev.ymemo/native');

Future<T?> _invoke<T>(String method, [Object? argument]) async {
  try {
    return await _channel.invokeMethod<T>(method, argument);
  } on PlatformException catch (e) {
    debugPrint('$method failed: ${e.message}');
    return null;
  } on MissingPluginException {
    return null;
  }
}

/// Path of the bundled sync daemon, or null when this build ships none.
Future<String?> syncBinaryPath() => _invoke<String>('syncBinaryPath');

/// What this phone should be called on the other devices' screens; see `deviceName` in
/// MainActivity. Null on a platform that has no answer, where the daemon's own default stands.
Future<String?> deviceName() => _invoke<String>('deviceName');

/// Wifi multicast lock, without which the stack drops the LAN pairing broadcast. Held only
/// while the pairing screen is open.
Future<void> acquireMulticastLock() => _invoke<bool>('acquireMulticastLock');
Future<void> releaseMulticastLock() => _invoke<void>('releaseMulticastLock');

/// Opens a link in the browser; the app never installs anything itself. False when nothing
/// could open it.
Future<bool> openUrl(String url) async => await _invoke<bool>('openUrl', url) ?? false;

/// Has another app show the file at [path], one of this app's own `opened` copies. False when
/// none can.
Future<bool> viewFile(String path) async => await _invoke<bool>('viewFile', path) ?? false;

/// Asks for a file to read, of any kind: its name and a descriptor the caller must close. Null
/// when the user backed out.
Future<({String name, int fd})?> pickFile() => Errand.run(() async {
      final picked = await _channel.invokeMapMethod<String, Object?>('pickFile');
      return picked == null ? null : (name: picked['name'] as String, fd: picked['fd'] as int);
    });

/// Keeps the window out of screenshots and the app switcher.
Future<void> setScreenshotBlock(bool secure) => _invoke<void>('setSecure', secure);

/// Hands the home-screen widgets a fresh snapshot to draw; see [home_widgets.dart].
Future<void> widgetPublish(String snapshot) => _invoke<void>('widgetPublish', snapshot);

/// The ids under `memos` and `folders` that widgets on the home screen are set to.
Future<Map<Object?, Object?>?> widgetPinned() =>
    _invoke<Map<Object?, Object?>>('widgetPinned');

/// The widget tap that launched the app, if it was one. Consumed by the call: asking twice
/// returns nothing the second time, which is what keeps a relaunch from repeating it.
Future<Map<Object?, Object?>?> takeWidgetAction() =>
    _invoke<Map<Object?, Object?>>('takeWidgetAction');

/// Whether the current network is one the user is not paying by the byte for. True when
/// there is no network at all, and on a platform with no host side to ask.
Future<bool> isUnmetered() async => await _invoke<bool>('isUnmetered') ?? true;

/// Hands `bytes` to the system's own "save as", under `name`. True when a file was written.
///
/// The picker is the whole of the permission story: the user names the place and the app
/// writes the one file they chose. Null when they backed out, which is no failure; false for
/// every other way it did not happen, and the caller says so.
Future<bool?> saveAs({
  required String name,
  required String mime,
  required Uint8List bytes,
}) =>
    Errand.run(() async {
      final answer = await _invoke<String>('saveAs', {'name': name, 'mime': mime, 'bytes': bytes});
      return answer == 'cancelled' ? null : answer == 'saved';
    });

/// Asks where a new file should go and has [write] fill it, given a descriptor it must close.
/// Answers like [saveAs]; for a file too large to hand over in one piece.
Future<bool?> createFile({
  required String name,
  required String mime,
  required Future<void> Function(int fd) write,
}) async {
  final fd = await Errand.run(() => _invoke<Object>('createFile', {'name': name, 'mime': mime}));
  if (fd is! int) return fd == 'cancelled' ? null : false;
  try {
    await write(fd);
    return true;
  } catch (_) {
    await _invoke<void>('discardFile'); // half a file would pass for a backup
    rethrow;
  }
}

/// A HEIC or AVIF picture as a JPEG, or null when this phone cannot decode it. The desktop has
/// no decoder for either; see `sharedPicture` in `ui_util.dart`.
Future<Uint8List?> toJpeg(Uint8List bytes) => _invoke<Uint8List>('toJpeg', bytes);

/// Offers a memo's text to another app through the system share sheet. False when there is
/// no sheet to show, or no host side to show it.
Future<bool> shareText({required String title, required String text}) async =>
    await _invoke<bool>('shareText', {'title': title, 'text': text}) ?? false;

/// Calls the host pushes at us, by method name.
///
/// One map rather than one `setMethodCallHandler` per feature: the channel keeps a **single**
/// handler, so a second registration would silently unsubscribe the first — which is how a
/// widget tap would quietly stop opening its memo the day something else started listening.
final _incoming = <String, void Function(Object?)>{};
bool _listening = false;

void _listen(String method, void Function(Object?) handler) {
  _incoming[method] = handler;
  if (_listening) return;
  _listening = true;
  _channel.setMethodCallHandler((call) async {
    _incoming[call.method]?.call(call.arguments);
  });
}

/// Called when a widget is tapped while the app is already running, which arrives as
/// `onNewIntent` rather than as a launch.
void onWidgetAction(void Function(Map<Object?, Object?>) handler) {
  _listen('widgetAction', (args) {
    if (args is Map) handler(args);
  });
}

/// Called when the network changes underfoot, with the new answer to [isUnmetered].
void onNetworkChanged(void Function(bool unmetered) handler) {
  _listen('networkChanged', (args) => handler(args as bool? ?? true));
}
