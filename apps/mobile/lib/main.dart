// Ymemo mobile: lock screen, memo list, memo editor.
// `lib/src/rust/` is flutter_rust_bridge codegen output and is committed; see the README.
// After changing api.rs, run `flutter_rust_bridge_codegen generate` first.
//
// No strings are written here. They come from the **same catalog** as the desktop
// (i18n/*.json at the repo root) through `mobileStrings()`, so the UI never drifts from the
// language of the core's error messages. To add one, put a `mobile.*` key in ko.json and
// en.json and a field in FfiStrings in crates/ymemo-ffi; the ymemo-i18n tests check it.

import 'dart:async';
import 'dart:io' show Platform;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:path_provider/path_provider.dart';

import 'errand.dart';
import 'home_widgets.dart' as widgets;
import 'host.dart' as host;
import 'opened_files.dart';
import 'pending_edits.dart';
import 'screens/lock_screen.dart';
import 'screens/memo_list_screen.dart';
import 'security.dart';
import 'settings.dart';
import 'src/rust/api.dart';
import 'src/rust/frb_generated.dart';
import 'sync.dart';
import 'theme.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();

  // Android 15 draws every app edge to edge whether it asks to or not, so the system bars
  // sit *on top of* the UI. Asking for it explicitly makes older versions behave the same
  // way instead of leaving two layouts to reason about; `bottomInset` below is what keeps
  // content out from under the gesture bar.
  await SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);

  // Every path the app uses is derived here, once. The vault directory in particular is
  // shared between the two: it is what the daemon syncs and what the vault is opened from,
  // and two spellings of it would mean syncing one directory while reading another.
  final docs = await getApplicationDocumentsDirectory();

  // The core writes its failures to <docs>/ymemo.log from here on. Android sends a process's
  // stderr to /dev/null, so before this every `diag!` in Rust was simply lost on the one
  // platform a bug report comes from. Flutter's own errors go to the same file: `debugPrint`
  // is a swappable function pointer, and everything in the framework routes through it.
  await diagInit(dir: docs.path);
  final flutterPrint = debugPrint;
  debugPrint = (String? message, {int? wrapWidth}) {
    flutterPrint(message, wrapWidth: wrapWidth);
    if (message == null) return;
    // Swallowed on purpose: an error escaping here would be reported through `debugPrint`,
    // which is this function, and a log that cannot write would spin instead of failing
    // quietly. Framework errors need no separate hook — `presentError` prints through this.
    unawaited(diagLog(message: message).catchError((_) {}));
  };
  // An error nobody awaited — a timer's callback, a fire-and-forget future — never reaches
  // `presentError`; it goes here, and with no handler the engine logs it to stderr, which on
  // Android is nowhere. Returning true says it has been dealt with: the app carries on.
  ui.PlatformDispatcher.instance.onError = (error, stack) {
    debugPrint('uncaught: $error\n$stack');
    return true;
  };

  final settings = await SettingsStore.load('${docs.path}/settings.json');

  // Language before anything is drawn, so the core's error messages and the screens speak
  // the same one. "auto" is the system locale; an unknown value falls back to it anyway.
  await setLanguage(
    code: settings.value.lang == 'auto' ? Platform.localeName : settings.value.lang,
  );
  widgets.widgetLang = settings.value.lang;

  final sync = SyncController(
    SyncPaths(
      homeDir: '${docs.path}/syncthing',
      vaultDir: '${docs.path}/vault',
    ),
    readTiming: () => (
      watchDelaySeconds: settings.value.watchDelaySeconds,
      rescanSeconds: settings.value.rescanSeconds,
      keepVersionsDays: settings.value.keepVersionsDays,
    ),
    readWifiOnly: () => settings.value.wifiOnlySync,
  );

  runApp(YmemoApp(
    strings: await mobileStrings(),
    sync: sync,
    settings: settings,
    cacheDbPath: '${docs.path}/ymemo.db',
  ));

  // Not awaited: the daemon's first start generates a device key and takes seconds, and the
  // lock screen has nothing to wait for. It comes up **before unlocking** on purpose — a new
  // device pairs and receives vault.json first, otherwise unlocking would create a second
  // vault with a different salt that could never converge with the first.
  unawaited(sync.init());
}

/// The app, and the two things that outlive any single screen: whether the vault is open, and
/// the lifecycle watch that closes it when the app is left.
///
/// Lock state is held here rather than expressed by navigation, because locking has to be
/// able to happen while any screen is on top — including an editor pushed over the list.
class YmemoApp extends StatefulWidget {
  const YmemoApp({
    super.key,
    required this.strings,
    required this.sync,
    required this.settings,
    required this.cacheDbPath,
  });

  final FfiStrings strings;
  final SyncController sync;
  final SettingsStore settings;

  /// Device-local SQLite cache; rebuilt from the logs, never synced.
  final String cacheDbPath;

  @override
  State<YmemoApp> createState() => _YmemoAppState();
}

class _YmemoAppState extends State<YmemoApp> with WidgetsBindingObserver {
  final _navigator = GlobalKey<NavigatorState>();
  final _session = const SessionStore();

  late FfiStrings _strings = widget.strings;
  bool _unlocked = false;

  /// Whether the vault is about to be opened with the stored key, and whether it is right now.
  bool _restoring = true;
  bool _opening = false;

  /// The close under way, if any.
  Future<void>? _closing;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    Errand.onOverdue = _lockIfOverdue;
    // The app-switcher thumbnail is taken as the app leaves, so the flag has to be on well
    // before that — not at the moment of leaving.
    host.setScreenshotBlock(widget.settings.value.lockOnBackground);
    // Before the first frame: a widget tap is what started the app in the first place, and
    // it has to be waiting when the list (or the lock screen ahead of it) comes up.
    unawaited(widgets.startWidgetRequests());
    _restoreSession();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final leaving = state == AppLifecycleState.paused ||
        state == AppLifecycleState.detached ||
        state == AppLifecycleState.hidden;
    if (leaving) unawaited(_leaving());
    if (state == AppLifecycleState.resumed) {
      OpenedFiles.back();
      _reopenIfBack();
    }
  }

  Future<void> _leaving() async {
    // Written first, whatever else happens: Android may kill a process in the background,
    // and an open editor otherwise only saves on the way back.
    await PendingEdits.flush(closing: false);
    // Not for the camera or a file picker the app itself put up: what comes back from it
    // needs the memo it was for.
    if (!Errand.running) await _lockIfLeft();
    // The list under an open editor does not tell the home screen what was written.
    if (_unlocked && PendingEdits.editing) await widgets.publishWidgets();
  }

  /// Closes the vault when the settings say leaving the app does.
  Future<void> _lockIfLeft() async {
    if (_unlocked && widget.settings.value.lockOnBackground) {
      // The session is deliberately **kept**: this closes the vault so the memos are not
      // sitting open behind the app switcher, but it is not the user saying "ask me again".
      // Manual lock is what clears the session, exactly as on the desktop.
      await _closeVault(reopen: true);
    }
  }

  /// Back from an errand that took too long. While the session lasts, coming back would only
  /// open the vault again, and the photo just taken would be lost with its editor.
  Future<void> _lockIfOverdue() async {
    if (await _session.read() == null) await _lockIfLeft();
  }

  /// Opens a vault that leaving the app closed, now that the app is back. With no session
  /// left this ends at the password.
  void _reopenIfBack() {
    if (_restoring &&
        !_opening &&
        _closing == null &&
        WidgetsBinding.instance.lifecycleState == AppLifecycleState.resumed) {
      unawaited(_restoreSession());
    }
  }

  /// Opens the vault straight away when a stored key is still valid, so "stay unlocked for N
  /// days" means what it says, at the start and on the way back alike. A failure falls back to
  /// the password and keeps the key: a full disk is no reason to forget it.
  Future<void> _restoreSession() async {
    _opening = true;
    unawaited(OpenedFiles.clear()); // what a lock or a killed app left
    final session = await _session.read();
    if (session != null) {
      try {
        await vaultOpenWithKey(
          vaultDir: widget.sync.paths.vaultDir,
          cacheDbPath: widget.cacheDbPath,
          key: Uint8List.fromList(session.key),
        );
        _unlocked = true;
      } catch (e) {
        debugPrint('stored key did not open the vault, asking for the password: $e');
      }
    }
    _opening = false;
    if (mounted) setState(() => _restoring = false);
    await _lockIfAway();
  }

  /// The language the core picks from the same setting: Korean for anything it has no words
  /// in (`ymemo_i18n::system_lang`).
  Locale get _locale {
    final lang = widget.settings.value.lang;
    final code = lang == 'auto' ? Platform.localeName : lang;
    return Locale(code.toLowerCase().startsWith('en') ? 'en' : 'ko');
  }

  /// Switches the language everywhere at once: the core's messages and the screens come from
  /// the same catalog, so one re-read is the whole job.
  Future<void> _applyLanguage(String lang) async {
    await setLanguage(code: lang == 'auto' ? Platform.localeName : lang);
    widgets.widgetLang = lang;
    // The widgets speak it too, from the next snapshot on — which is this one.
    unawaited(widgets.publishWidgets());
    final strings = await mobileStrings();
    if (mounted) setState(() => _strings = strings);
  }

  /// A password unlock succeeded: keep the key for as long as the settings allow.
  Future<void> _onUnlocked() async {
    try {
      final key = await vaultKey();
      await _session.write(key, widget.settings.value.unlockDays);
      // A key the fingerprint releases can go stale; this is the one that just worked.
      const biometric = BiometricStore();
      if (widget.settings.value.biometricUnlock && await biometric.enrolled) {
        await biometric.enable(key);
      }
    } catch (e) {
      debugPrint('could not store the session key: $e');
    }
    if (mounted) setState(() => _unlocked = true);
    await _lockIfAway();
  }

  /// The app was left while the vault was still opening, when there was nothing to close yet:
  /// it stayed open in the background until the app was left once more.
  Future<void> _lockIfAway() async {
    final state = WidgetsBinding.instance.lifecycleState;
    if (state == AppLifecycleState.paused || state == AppLifecycleState.hidden) {
      await _lockIfLeft();
    }
  }

  /// The user asked to lock: close the vault **and** forget the key, or the lock button would
  /// mean nothing on the next start.
  Future<void> _lockNow() async {
    await _session.forget();
    await _closeVault();
  }

  /// One close at a time: leaving reports itself twice (hidden, then paused), and a second
  /// close still on its way shut the vault that coming back had just opened.
  Future<void> _closeVault({bool reopen = false}) async {
    await (_closing ??= _close(reopen: reopen).whenComplete(() => _closing = null));
    _reopenIfBack();
  }

  /// [reopen] when the vault may open by itself on the way back; the screen then waits for
  /// that instead of asking for a password first.
  Future<void> _close({required bool reopen}) async {
    // Whatever the open editor holds goes into the vault before the vault goes. Closing it
    // first, then popping the editor, lost every word typed since the editor opened.
    await PendingEdits.flush(closing: true);
    try {
      await vaultClose();
    } catch (e) {
      debugPrint('could not close the vault: $e');
    }
    unawaited(OpenedFiles.clearOnLock());
    // A locked app that left its memos spread across the home screen would not be locked.
    await widgets.hideWidgets();
    if (mounted) {
      setState(() {
        _unlocked = false;
        _restoring = reopen;
      });
    }
    // A new recovery code first: the screen going dark while it was being copied out took it
    // away, with the code before it already dead.
    if (recoveryCodeOnScreen case final shown?) await shown;
    // Whatever was pushed over the list goes with it; an editor left on top would be showing
    // a memo from a vault that is no longer open.
    _navigator.currentState?.popUntil((route) => route.isFirst);
  }

  @override
  Widget build(BuildContext context) {
    // The status bar is the system's, drawn over our own background because the app is edge
    // to edge. Its icons have to follow whatever is under them: every AppBar sets them from its
    // theme (see `theme.dart`), and this covers the screens without one. Left to Flutter's
    // default they were light on the cream paper, where the clock vanished — and a note's
    // screens stay light in dark mode, which is why this is not simply the phone's setting.
    // `systemNavigationBar` is left alone: the gesture bar draws its own contrast.
    SystemChrome.setSystemUIOverlayStyle(
        overlayFor(WidgetsBinding.instance.platformDispatcher.platformBrightness));
    return MaterialApp(
      title: 'Ymemo',
      navigatorKey: _navigator,
      // The framework's own words ("Paste", "Back") in the language the app is set to; they
      // were English over a Korean memo.
      locale: _locale,
      supportedLocales: const [Locale('ko'), Locale('en')],
      localizationsDelegates: GlobalMaterialLocalizations.delegates,
      theme: ymemoTheme(Brightness.light),
      darkTheme: ymemoTheme(Brightness.dark),
      themeMode: ThemeMode.system,
      home: _restoring
          // Reading one key out of the keystore and opening the vault. Showing the lock screen
          // first would make an auto-unlock look like a password prompt that flashed past. The
          // app's mark and what it is doing, rather than a lone spinner on a blank page, which
          // on a slow start read as the app having hung.
          ? Scaffold(
              body: Center(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Image.asset('assets/logo.png', width: 88, height: 88),
                    const SizedBox(height: 20),
                    Text(_strings.opening),
                    const SizedBox(height: 14),
                    const SizedBox(
                      width: 120,
                      child: LinearProgressIndicator(
                        minHeight: 3,
                        borderRadius: BorderRadius.all(Radius.circular(2)),
                      ),
                    ),
                  ],
                ),
              ),
            )
          : _unlocked
              ? MemoListScreen(
                  strings: _strings,
                  sync: widget.sync,
                  settings: widget.settings,
                  onLock: _lockNow,
                  onLanguageChanged: _applyLanguage,
                )
              : LockScreen(
                  strings: _strings,
                  sync: widget.sync,
                  settings: widget.settings,
                  cacheDbPath: widget.cacheDbPath,
                  onUnlocked: _onUnlocked,
                ),
    );
  }
}
