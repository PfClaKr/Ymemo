import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';
import 'package:ymemo_mobile/sync.dart';

/// A daemon that can be killed, and that only `syncStart` brings back.
class _Daemon implements RustLibApi {
  bool alive = false;
  int starts = 0;

  @override
  Future<String> crateApiSyncStart(
      {required String binaryPath, required String homeDir, required String vaultDir}) async {
    starts++;
    alive = true;
    return 'code';
  }

  @override
  Future<void> crateApiSyncSetPaused({required bool paused}) async {}

  @override
  Future<List<FfiPendingDevice>> crateApiSyncPendingDevices() async =>
      alive ? [] : throw Exception('connection refused');

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  final daemon = _Daemon();
  RustLib.initMock(api: daemon);

  testWidgets('a daemon that dies while the app is open is started again', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'),
        (call) async => call.method == 'syncBinaryPath' ? '/libsyncthing.so' : null);
    final sync = SyncController(const SyncPaths(homeDir: '/nowhere', vaultDir: '/nowhere/vault'));
    await sync.init();
    expect(sync.running, isTrue);
    await tester.pump(const Duration(seconds: 20));
    expect(daemon.starts, 1);

    daemon.alive = false;
    for (var i = 0; i < 5; i++) {
      await tester.pump(const Duration(seconds: 2));
    }
    expect(daemon.starts, 2);
    expect(sync.running, isTrue);

    // One that keeps dying is not started over and over.
    for (var i = 0; i < 20; i++) {
      daemon.alive = false;
      await tester.pump(const Duration(seconds: 2));
    }
    expect(daemon.starts, 2);
    sync.dispose();
  });
}
