/// Trips to another app that this app sent the user on: the camera, a picker, "save as".
/// They cover the app, so "lock when leaving the app" closed the vault under the editor, and
/// a photo taken for a memo came back to a locked app and was thrown away.
library;

class Errand {
  Errand._();

  /// Longer than this is not an errand any more.
  static const _limit = Duration(minutes: 5);

  static bool _running = false;

  /// Whether the app is away on one right now.
  static bool get running => _running;

  /// What closes the vault after all, on the way back from one that took too long.
  static Future<void> Function()? onOverdue;

  static Future<T> run<T>(Future<T> Function() trip) async {
    final since = DateTime.now();
    _running = true;
    try {
      return await trip();
    } finally {
      _running = false;
      if (DateTime.now().difference(since) > _limit) await onOverdue?.call();
    }
  }
}
