/// Copies of attached files, in plaintext for another app to show: gone when the vault is
/// locked and at the start. Showing one leaves the app, which may lock it; that copy stays
/// until the way back, or there would be nothing to show.
library;

import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

import 'host.dart' as host;
import 'src/rust/api.dart';

class OpenedFiles {
  OpenedFiles._();

  /// Whether another app has just been given one.
  static bool _showing = false;

  static Future<Directory> _dir() async =>
      Directory('${(await getTemporaryDirectory()).path}/opened');

  /// Has another app show the file. False when none can.
  static Future<bool> show(FfiFile file) async {
    final copy = await fileOpenCopy(id: file.id, dir: (await _dir()).path);
    _showing = true;
    final shown = await host.viewFile(copy);
    if (!shown) _showing = false;
    return shown;
  }

  /// The app is in front again.
  static void back() => _showing = false;

  static Future<void> clearOnLock() async {
    if (!_showing) await clear();
  }

  static Future<void> clear() async {
    try {
      final dir = await _dir();
      if (await dir.exists()) await dir.delete(recursive: true);
    } catch (e) {
      debugPrint('could not clear the opened files: $e');
    }
  }
}
