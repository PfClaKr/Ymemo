// Sync lifecycle for the mobile app.
//
// The daemon is the same bundled syncthing the desktop runs, driven by the same core code
// (crates/ymemo-ffi exposes it as sync_*). Two things are mobile-specific:
//
//  - **Where the binary is.** Android only executes binaries from the native library
//    directory, so it ships as `libsyncthing.so` and MainActivity hands the path over the
//    `dev.ymemo/native` channel. No path, no sync: the app then runs local-only rather than
//    refusing to start, which is what a debug build without the bundled daemon does.
//  - **When it runs.** Only while the app is in the foreground. Android freezes background
//    processes anyway, so keeping it alive would mean a foreground service and a permanent
//    notification for a memo app that syncs perfectly well whenever it is opened. And only
//    with a device to sync with, or one being linked: see [SyncController.startIfNeeded].
//
// It starts **before the vault is unlocked**, exactly as on the desktop: a brand-new device
// has to pair and receive vault.json first, or unlocking would create a second vault with a
// different salt and the two would never converge.

import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:flutter/widgets.dart';

import 'errors.dart';
import 'host.dart' as host;
import 'src/rust/api.dart' as ffi;

/// Where the app keeps the daemon's own state and the synced vault.
class SyncPaths {
  const SyncPaths({required this.homeDir, required this.vaultDir});

  /// syncthing's config and database — device-local, never synced.
  final String homeDir;

  /// The shared folder: vault.json and the per-device logs.
  final String vaultDir;
}

/// Runs the daemon while the app is in the foreground and exposes what the UI shows.
///
/// A [ChangeNotifier] rather than anything larger: three screens read it and nothing else in
/// the app has state worth a framework.
class SyncController extends ChangeNotifier with WidgetsBindingObserver {
  SyncController(this.paths, {this.readTiming, this.readWifiOnly});

  /// Where the sync timings come from, read at the moment the daemon comes up.
  ///
  /// A callback rather than two numbers, because the settings can change while the app runs
  /// and the daemon restarts every time the app returns to the foreground; reading them at
  /// the moment of use is what keeps the two from drifting apart.
  final ({int watchDelaySeconds, int rescanSeconds, int keepVersionsDays}) Function()?
      readTiming;

  /// Whether the user asked to hold syncing on metered networks. Read on demand for the same
  /// reason as [readTiming]: the setting outlives any one daemon.
  final bool Function()? readWifiOnly;

  /// How long a join broadcasts before giving up. Each attempt costs both sides an Argon2
  /// derivation, so this is a handful of retries, not a busy loop.
  static const int _joinTimeoutSecs = 8;

  /// How often incoming requests are polled for while the daemon is up. Answering one means
  /// a person walking to another device, so seconds are plenty and a tighter loop would only
  /// spend REST calls and battery.
  static const _pendingPoll = Duration(seconds: 2);

  final SyncPaths paths;

  String? _binaryPath;
  String? _code;
  String? _error;
  bool _starting = false;

  List<ffi.FfiPendingDevice> _pending = const [];
  Timer? _pendingTimer;

  /// True while transfer is held back because this network is metered and the user asked for
  /// Wi-Fi only. Kept as state because the *reason* has to reach the sync screen: a paused
  /// folder with no explanation is indistinguishable from sync being broken.
  bool _pausedForMetered = false;
  bool get pausedForMetered => _pausedForMetered;

  /// Devices asking to be let in, oldest first. Polled here rather than by the screen so the
  /// app-bar button can badge itself without the pairing screen being open.
  List<ffi.FfiPendingDevice> get pending => _pending;

  /// This device's pairing code, once the daemon is up.
  String? get pairingCode => _code;

  /// The last failure, in the catalog's language; cleared by a successful start.
  String? get error => _error;

  bool get starting => _starting;
  bool get running => _code != null;

  /// Not running because there is nothing to run for; opening the pairing screen starts it.
  bool get idle => available && !running && !_starting && _error == null;

  /// False when this build ships no daemon — the UI says so instead of offering pairing.
  bool get available => _binaryPath != null;

  /// When the pairing screen was last open. The other device may take a while to answer, and
  /// the app be left meanwhile to send it the code.
  DateTime? _paired;
  static const _pairingFor = Duration(minutes: 30);

  /// Starts the daemon for the pairing screen, which shows the code it has.
  Future<void> startForPairing() {
    _paired = DateTime.now();
    return start();
  }

  /// Starts the daemon if there is a device to sync with, or if this one is new and about to
  /// be linked. With neither it only cost memory and battery for as long as the app was open.
  Future<void> startIfNeeded() async {
    final paired = _paired;
    final pairing = paired != null && DateTime.now().difference(paired) < _pairingFor;
    if (pairing || !File('${paths.vaultDir}/vault.json').existsSync() || _isShared()) {
      await start();
    } else {
      notifyListeners();
    }
  }

  /// Whether the vault folder has a second device in it, from the daemon's own config: the
  /// core's `Syncthing::is_folder_shared`. One that cannot be read counts as shared.
  bool _isShared() {
    final config = File('${paths.homeDir}/config.xml');
    if (!config.existsSync()) return false;
    try {
      final folder = RegExp(r'<folder [^>]*\bid="ymemo-vault".*?</folder>', dotAll: true)
          .stringMatch(config.readAsStringSync());
      return '<device '.allMatches(folder ?? '').length > 1; // this device is one of them
    } on FileSystemException {
      return true;
    }
  }

  /// Begins observing the lifecycle and starts the daemon. Call once, at app start.
  Future<void> init() async {
    WidgetsBinding.instance.addObserver(this);
    // Walking out of the house is exactly when this matters, so it is a subscription rather
    // than something checked on the next start.
    host.onNetworkChanged((unmetered) => applyNetworkPolicy(unmetered: unmetered));
    _binaryPath = await _findBinary();
    if (_binaryPath == null) {
      notifyListeners(); // available == false; the UI explains it
      return;
    }
    await startIfNeeded();
  }

  @override
  void dispose() {
    _pendingTimer?.cancel();
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    switch (state) {
      case AppLifecycleState.resumed:
        startIfNeeded();
      case AppLifecycleState.paused:
      case AppLifecycleState.detached:
      case AppLifecycleState.hidden:
        stop();
      case AppLifecycleState.inactive:
        break; // a passing overlay is not a reason to tear the daemon down
    }
  }

  /// What the app last asked for, and the one run bringing the daemon to it. Leaving and
  /// coming back within a start's few seconds used to run both at once, and whichever ended
  /// last decided — a daemon left up in the background, or down in the foreground.
  bool _wanted = false;
  Future<void>? _settling;

  /// Starts the daemon if it is not already running. Safe to call repeatedly — the Rust side
  /// is idempotent — which is what makes it usable straight from the lifecycle callback.
  Future<void> start() {
    _wanted = true;
    return _settling ??= _settle();
  }

  /// Stops the daemon. Errors are swallowed: this runs while the app is going away.
  Future<void> stop() {
    _wanted = false;
    return _settling ??= _settle();
  }

  Future<void> _settle() async {
    try {
      bool want;
      do {
        want = _wanted;
        await (want ? _bringUp() : _takeDown());
      } while (want != _wanted);
    } finally {
      _settling = null;
    }
  }

  Future<void> _bringUp() async {
    final binary = _binaryPath;
    if (binary == null) return;
    _starting = true;
    notifyListeners();
    try {
      // The first start generates the device key and takes a few seconds; this runs on a
      // worker thread, so the UI keeps drawing.
      _code = await ffi.syncStart(
        binaryPath: binary,
        homeDir: paths.homeDir,
        vaultDir: paths.vaultDir,
      );
      _error = null;
      // Syncthing's own config, so it has to be pushed after every start — the daemon is a
      // fresh process each time and only remembers what its config.xml already said.
      //
      // The name goes first, and before anything can pair: Syncthing keeps the name it first
      // learned for a device, so a peer that connects before this would file this phone under
      // the hostname Android gives it, which is `localhost`.
      final name = await host.deviceName();
      if (name != null && name.isNotEmpty) {
        try {
          await ffi.syncSetDeviceName(name: name);
        } catch (e) {
          // A nameless device is still a working one.
          debugPrint('could not set the device name: $e');
        }
      }
      await _applyTiming();
      await applyNetworkPolicy();
      _startPendingPoll();
    } catch (e) {
      _code = null;
      _error = errorMessage(e);
    } finally {
      _starting = false;
      notifyListeners();
    }
  }

  /// Hands the daemon the watch delay, the rescan interval and how long it may keep replaced
  /// copies. Best effort: a failure here costs slower sync or more disk, never a start.
  Future<void> _applyTiming() async {
    final t = readTiming?.call();
    if (t == null) return;
    try {
      await ffi.syncSetTiming(
        watchDelaySeconds: t.watchDelaySeconds,
        rescanSeconds: t.rescanSeconds,
      );
    } catch (e) {
      debugPrint('could not apply the sync timing: $e');
    }
    try {
      await ffi.syncSetVersioning(keepDays: t.keepVersionsDays);
    } catch (e) {
      debugPrint('could not apply the version retention: $e');
    }
  }

  /// Holds or releases transfer according to the setting and the network underneath.
  ///
  /// Called when the daemon starts, when the network changes and when the switch is flipped —
  /// all three change the answer, and none of them is more authoritative than the others, so
  /// each just recomputes it. A network change brings its own answer in [unmetered].
  Future<void> applyNetworkPolicy({bool? unmetered}) async {
    final wifiOnly = readWifiOnly?.call() ?? false;
    final shouldPause = wifiOnly && !(unmetered ?? await host.isUnmetered());
    try {
      await ffi.syncSetPaused(paused: shouldPause);
    } catch (e) {
      debugPrint('could not apply the network policy: $e');
      return;
    }
    if (shouldPause != _pausedForMetered) {
      _pausedForMetered = shouldPause;
      notifyListeners();
    }
  }

  void _startPendingPoll() {
    _pendingTimer?.cancel();
    _pendingTimer = Timer.periodic(_pendingPoll, (_) => refreshPending());
    unawaited(refreshPending());
  }

  /// Re-reads the pending requests and notifies if the set changed.
  ///
  /// Compared by id rather than replaced outright: a rebuild every two seconds would rebuild
  /// the pairing screen under the user's finger for nothing.
  Future<void> refreshPending() async {
    List<ffi.FfiPendingDevice> next;
    try {
      next = await pendingDevices();
    } catch (e) {
      // Offline or shutting down; the next tick tries again.
      debugPrint('could not read the pending devices: $e');
      await _reviveIfGone();
      return;
    }
    _unanswered = 0;
    if (!running) return; // stopped while asking
    final same = next.length == _pending.length &&
        List.generate(next.length, (i) => next[i].id == _pending[i].id).every((v) => v);
    _pending = next;
    if (!same) notifyListeners();
  }

  int _unanswered = 0;
  DateTime? _revivedAt;

  /// Starts the daemon again once it has stopped answering. Until the app was left and come
  /// back to, a dead one kept showing as running. At most once a minute.
  Future<void> _reviveIfGone() async {
    if (!_wanted || _starting || ++_unanswered < 3) return;
    final last = _revivedAt, now = DateTime.now();
    if (last != null && now.difference(last) < const Duration(minutes: 1)) return;
    _revivedAt = now;
    _unanswered = 0;
    await start();
  }

  /// Re-registers the vault directory with the daemon.
  ///
  /// [start] does it too, but it is idempotent by short-circuiting on an already running
  /// daemon, so the folder a reset removed would stay removed for the rest of the session.
  /// Called after a vault is created, which is the one moment that can follow a reset.
  /// The folder is a new one, so what is set on it has to be set again.
  Future<void> ensureFolder() async {
    await ffi.syncEnsureFolder(vaultDir: paths.vaultDir);
    await _applyTiming();
    await applyNetworkPolicy();
  }

  Future<void> _takeDown() async {
    if (_binaryPath == null) return;
    // Pairing mode goes with it. The socket is moot once Android freezes us, but the wifi
    // multicast lock would keep the radio awake in the background for nothing.
    await lanStop();
    try {
      await ffi.syncStop();
    } catch (_) {
      // Nothing useful to do — the process is being backgrounded either way.
    }
    _code = null;
    _pendingTimer?.cancel();
    _pendingTimer = null;
    _pending = const [];
    notifyListeners();
  }

  /// Registers a scanned or typed code and returns the peer's device id.
  ///
  /// Only this device's half of the link. It now starts dialling a device that has never
  /// heard of it, and nothing syncs until **that** device allows the request — which is what
  /// the returned id is for: the screen waits on it and shows [verificationCode] meanwhile.
  Future<String> pairWith(String code) => ffi.syncPairWith(code: code);

  // ---- Incoming requests ---------------------------------------------------------------
  //
  // The mirror image of pairWith: a device that scanned *our* code is dialling us, the
  // daemon refuses the caller it does not know and files it, and these three answer it.

  /// Devices asking to be let in, oldest first, minus the ones already rejected.
  Future<List<ffi.FfiPendingDevice>> pendingDevices() async {
    if (!running) return const [];
    return ffi.syncPendingDevices();
  }

  /// Lets a device in, completing the link.
  Future<void> approveDevice(String deviceId) async {
    await ffi.syncApproveDevice(deviceId: deviceId);
    await refreshPending(); // drop it from the screen now, not on the next tick
  }

  /// Turns a device away and stops asking about it until the app is restarted.
  Future<void> rejectDevice(String deviceId) async {
    await ffi.syncRejectDevice(deviceId: deviceId);
    await refreshPending();
  }

  /// The eight characters [peerDeviceId] is showing on its own approval screen.
  Future<String> verificationCode(String peerDeviceId) =>
      ffi.syncVerificationCode(peerDeviceId: peerDeviceId);

  // ---- LAN pairing (the 6-digit code) -----------------------------------------------
  //
  // Both halves at once: whichever side answers registers the other, so unlike the QR path
  // there is nothing left to do on the other device. Pairing mode is on only while the
  // screen is open — it holds a UDP socket and a wifi multicast lock.

  /// Enters pairing mode; returns the code to show, or null when there is no daemon to pair.
  Future<String?> lanStart() async {
    if (!running) return null;
    // Without the multicast lock the wifi stack quietly drops the other device's broadcast.
    // Failing to take it is not fatal: on many devices the packet arrives anyway.
    await host.acquireMulticastLock();
    return ffi.lanStart();
  }

  /// Leaves pairing mode and drops the lock. Safe to call when it was never entered.
  Future<void> lanStop() async {
    await host.releaseMulticastLock();
    try {
      await ffi.lanStop();
    } catch (_) {
      // The screen is closing; there is nothing to report it to.
    }
  }

  /// The code currently on offer — it rotates every minute, so the screen re-reads it.
  Future<String?> lanCode() => ffi.lanCode();

  /// Devices that used *our* code, already registered by the Rust side.
  Future<List<String>> lanPollPaired() => ffi.lanPollPaired();

  /// Pairs with the device showing [code]. Null means nobody answered in time.
  Future<String?> lanJoin(String code) =>
      ffi.lanJoin(code: code, timeoutSecs: BigInt.from(_joinTimeoutSecs));

  /// Peers this vault is shared with. Empty while the daemon is down.
  Future<List<ffi.FfiSharedDevice>> devices() async {
    if (!running) return const [];
    return ffi.syncDevices();
  }

  Future<void> unpair(String deviceId) => ffi.syncUnpair(deviceId: deviceId);

  /// The daemon's path, or null where there is none to run.
  Future<String?> _findBinary() async {
    if (defaultTargetPlatform != TargetPlatform.android) return null; // iOS cannot exec a bundled binary at all
    return host.syncBinaryPath();
  }
}
