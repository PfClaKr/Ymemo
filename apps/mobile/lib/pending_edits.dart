/// The editor on screen, if any, and a way to write what is in it right now.
///
/// The editor saves on the way back, and that was the only time it saved. Leaving the app
/// with a memo open never goes back: with "lock when leaving the app" on — the default — the
/// vault was closed and the editor popped from under it, and without it Android may kill the
/// process in the background. Either way what had been typed since the editor opened was
/// gone, and a new memo left an empty row behind. Reproduced on the emulator: type into a new
/// memo, press home, come back — no text, one blank memo.
///
/// So the editor registers here while it is open, and whoever is about to take the vault
/// away (`YmemoApp` closing it, the app going to the background) calls [flush] first.
library;

import 'package:flutter/foundation.dart';

/// Goes up after every merge of the other devices' changes, for the editor to take in what
/// came for its own memo.
final vaultMerged = ValueNotifier<int>(0);

/// Writes the open editor did not make itself, a merge above all. While there is none, its
/// memo is as it last read it, and a save need not read every memo to find that out.
class OtherWrites {
  OtherWrites._();

  static int _running = 0;
  static int _done = 0;

  static Future<T> run<T>(Future<T> Function() write) => apart(() async {
        _running++;
        try {
          return await write();
        } finally {
          _running--;
          _done++;
        }
      });

  /// The last change asked for, null once it is done.
  static Future<void>? _last;

  /// Runs [change] when nothing else given here runs. Two saves at once can arrive in either
  /// order; and the editor reads its memo and writes the whole text back, so what a merge
  /// brought in between was written over, there and everywhere.
  static Future<T> apart<T>(Future<T> Function() change) {
    final run = _last?.then((_) => change()) ?? Future.sync(change);
    late final Future<void> done;
    void end([Object? _]) {
      if (identical(_last, done)) _last = null;
    }

    _last = done = run.then(end, onError: end);
    return run;
  }

  /// How many there have been, or null while one runs: what is read then may be older than it.
  static int? get settled => _running == 0 ? _done : null;
}

class PendingEdits {
  PendingEdits._();

  static Future<bool> Function({required bool closing})? _flush;

  /// The open editor's "write it now". One editor is open at a time.
  static void attach(Future<bool> Function({required bool closing}) flush) => _flush = flush;

  /// Called by the editor on its way out; a newer editor's hook is left alone.
  static void detach(Future<bool> Function({required bool closing}) flush) {
    if (_flush == flush) _flush = null;
  }

  /// Writes whatever the open editor holds. Never throws: it runs on the way to closing the
  /// vault, and a failure here must not keep the vault open.
  ///
  /// [closing] when the vault goes next and the editor with it. Otherwise the user may come
  /// back to the editor, and the memo under it has to still be there.
  ///
  /// False when it could not be written: the editor has said why, and holds the only copy.
  static Future<bool> flush({required bool closing}) async {
    try {
      return await _flush?.call(closing: closing) ?? true;
    } catch (_) {
      return false;
    }
  }
}
