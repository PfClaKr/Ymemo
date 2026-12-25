import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/screens/settings_screen.dart';
import 'package:ymemo_mobile/settings.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';
import 'package:ymemo_mobile/sync.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

/// A phone with no room left: nothing can be written.
class _Core implements RustLibApi {
  @override
  Future<FfiSettings> crateApiSettingsSave(
          {required String path, required FfiSettings settings}) async =>
      throw Exception('disk full');
  @override
  Future<String> crateApiAppVersion() async => '1';
  @override
  Future<Uint8List> crateApiVaultKey() async => Uint8List(32);
  @override
  Future<FfiRelease?> crateApiUpdateCheck() async => null;
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  setUpAll(() => RustLib.initMock(api: _Core()));

  Future<void> open(WidgetTester tester) async {
    tester.view.physicalSize = const Size(4500, 6000);
    addTearDown(tester.view.reset);
    await tester.pumpWidget(MaterialApp(
      home: SettingsScreen(
        strings: _Strings(),
        sync: SyncController(const SyncPaths(homeDir: '/nowhere', vaultDir: '/nowhere/vault')),
        settings: SettingsStore(
          path: '',
          initial: const FfiSettings(
            lang: 'auto',
            unlockDays: 7,
            lockOnBackground: true,
            biometricUnlock: false,
            updateCheck: true,
            mergeSeconds: 15,
            watchDelaySeconds: 1,
            rescanSeconds: 60,
            keepVersionsDays: 30,
            wifiOnlySync: false,
            lastUpdateCheck: 0,
            defaultColor: 'yellow',
          ),
        ),
        vaultDir: '',
        onLock: () async {},
        onLanguageChanged: (_) async {},
      ),
    ));
    await tester.pumpAndSettle();
  }

  final s = _Strings();
  final said = find.textContaining('disk full');

  testWidgets('a setting that was not stored says so', (tester) async {
    await open(tester);
    await tester.tap(find.text(s.lockOnBackground));
    await tester.pump();
    await tester.pump();
    expect(said, findsOneWidget);
    await tester.pumpAndSettle();
  });

  testWidgets('a fingerprint switch that stayed off leaves no key behind', (tester) async {
    FlutterSecureStorage.setMockInitialValues({});
    const channel = MethodChannel('plugins.flutter.io/local_auth');
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        channel, (call) async => call.method == 'getAvailableBiometrics' ? ['strong'] : true);
    await open(tester);
    await tester.tap(find.text(s.biometricUnlock));
    await tester.pump();
    await tester.pump();
    expect(said, findsOneWidget);
    expect(await const BiometricStore().enrolled, isFalse);
    await tester.pumpAndSettle();
  });

  testWidgets('the update check answers all the same', (tester) async {
    await open(tester);
    await tester.tap(find.byTooltip(s.updateNow));
    await tester.pumpAndSettle();
    expect(find.text(s.updateChecking), findsNothing);
    expect(find.text(s.updateLatest), findsOneWidget);
  });
}
