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
  bool recovery = false;

  @override
  Future<bool> crateApiVaultExists({required String vaultDir}) async => there;

  @override
  Future<bool> crateApiVaultHasRecoveryCode({required String vaultDir}) async => recovery;

  @override
  Future<int> crateApiPasswordMinChars() async => 8;

  @override
  Future<void> crateApiVaultOpen(
          {required String vaultDir, required String cacheDbPath, required String password}) async =>
      throw Exception('wrong');

  @override
  Future<void> crateApiVaultResetPasswordWithRecovery(
          {required String vaultDir, required String code, required String newPassword}) async =>
      throw Exception('no such code');

  @override
  Future<void> crateApiVaultReset({required String vaultDir, required String cacheDbPath}) async =>
      there = false;

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  final vault = _Vault();
  setUpAll(() => RustLib.initMock(api: vault));

  Future<void> start(WidgetTester tester) async {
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
  }

  testWidgets('after a wrong password the next one is typed straight over it', (tester) async {
    FlutterSecureStorage.setMockInitialValues({});
    await start(tester);
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'mistyped');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    final field = tester.widget<TextField>(find.byType(TextField));
    expect(field.focusNode!.hasFocus, isTrue);
    expect(field.controller!.selection, const TextSelection(baseOffset: 0, extentOffset: 8));
  });

  testWidgets('starting over says so and forgets the password that was tried', (tester) async {
    FlutterSecureStorage.setMockInitialValues({});
    await start(tester);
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
    final password = tester.widget<TextField>(find.byType(TextField).first);
    expect(password.controller!.text, isEmpty);
    // Ready to type into, without another tap.
    expect(password.focusNode!.hasFocus, isTrue);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('what was wrong with a recovery code does not follow back to the password',
      (tester) async {
    FlutterSecureStorage.setMockInitialValues({});
    vault
      ..there = true
      ..recovery = true;
    await start(tester);
    final s = _Strings();
    await tester.tap(find.text(s.forgotPassword));
    await tester.pump();
    for (final (i, text) in ['AAAA', 'a new password', 'a new password'].indexed) {
      await tester.enterText(find.byType(TextField).at(i), text);
      await tester.pump();
    }
    await tester.tap(find.text(s.resetPassword));
    await tester.pump();
    await tester.pump();
    final wrong = find.textContaining('no such code');
    expect(wrong, findsOneWidget);
    await tester.ensureVisible(find.text(s.cancel));
    await tester.tap(find.text(s.cancel));
    await tester.pump();
    expect(find.text(s.masterPassword), findsOneWidget);
    expect(wrong, findsNothing);
    await tester.pumpWidget(const SizedBox());
  });
}
