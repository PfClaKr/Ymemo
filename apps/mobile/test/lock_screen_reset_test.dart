import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:ymemo_mobile/screens/lock_screen.dart';
import 'package:ymemo_mobile/settings.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';
import 'package:ymemo_mobile/sync.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

class _Vault implements RustLibApi {
  bool there = true;

  @override
  Future<bool> crateApiVaultExists({required String vaultDir}) async => there;

  @override
  Future<bool> crateApiVaultHasRecoveryCode({required String vaultDir}) async => false;

  @override
  Future<int> crateApiPasswordMinChars() async => 8;

  @override
  Future<void> crateApiVaultOpen(
          {required String vaultDir, required String cacheDbPath, required String password}) async =>
      throw Exception('wrong');

  @override
  Future<void> crateApiVaultReset({required String vaultDir, required String cacheDbPath}) async =>
      there = false;

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  setUpAll(() => RustLib.initMock(api: _Vault()));

  testWidgets('starting over says so and forgets the password that was tried', (tester) async {
    FlutterSecureStorage.setMockInitialValues({});
    await tester.pumpWidget(MaterialApp(
      home: LockScreen(
        strings: _Strings(),
        sync: SyncController(const SyncPaths(homeDir: '/nowhere', vaultDir: '/nowhere/vault')),
        settings: SettingsStore(
          path: '',
          initial: const FfiSettings(
            lang: 'auto',
            unlockDays: 7,
            lockOnBackground: true,
            biometricUnlock: false,
            updateCheck: false,
            mergeSeconds: 15,
            watchDelaySeconds: 1,
            rescanSeconds: 60,
            keepVersionsDays: 7,
            wifiOnlySync: false,
            lastUpdateCheck: 0,
            defaultColor: 'yellow',
          ),
        ),
        cacheDbPath: '',
        onUnlocked: () async {},
      ),
    ));
    await tester.pump();
    final s = _Strings();
    await tester.enterText(find.byType(TextField), 'not the password');
    await tester.pump();
    await tester.tap(find.text(s.unlock));
    await tester.pump();
    await tester.pump();
    for (final button in [s.forgotPassword, s.resetVault, s.resetVaultConfirm]) {
      await tester.tap(find.text(button));
      await tester.pump();
    }
    for (var i = 0; i < 10; i++) {
      await tester.pump(const Duration(milliseconds: 50));
    }
    expect(find.text(s.setupQuestion), findsOneWidget);
    expect(find.text(s.resetDone), findsOneWidget);

    await tester.tap(find.text(s.setupNewTitle));
    await tester.pump();
    expect(tester.widget<TextField>(find.byType(TextField).first).controller!.text, isEmpty);
    await tester.pumpWidget(const SizedBox());
  });
}
