import 'dart:collection';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/errand.dart';
import 'package:ymemo_mobile/main.dart';
import 'package:ymemo_mobile/screens/lock_screen.dart';
import 'package:ymemo_mobile/screens/memo_list_screen.dart';
import 'package:ymemo_mobile/security.dart';
import 'package:ymemo_mobile/settings.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';
import 'package:ymemo_mobile/sync.dart';

/// What the plugin keeps its values in, for a keystore that no longer gives anything up.
class _BrokenKeystore extends MapBase<String, String> {
  Never _broken() => throw PlatformException(code: 'Exception encountered');

  @override
  String? operator [](Object? key) => _broken();
  @override
  void operator []=(String key, String value) => _broken();
  @override
  Iterable<String> get keys => _broken();
  @override
  void clear() => _broken();
  @override
  String? remove(Object? key) => _broken();
}

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

class _Vault implements RustLibApi {
  bool open = false;
  int opened = 0;

  @override
  Future<void> crateApiVaultOpenWithKey(
      {required String vaultDir, required String cacheDbPath, required List<int> key}) async {
    await Future<void>.delayed(const Duration(milliseconds: 50));
    open = true;
    opened++;
  }

  @override
  Future<void> crateApiVaultClose() async {
    await Future<void>.delayed(const Duration(milliseconds: 50));
    open = false;
  }

  @override
  Future<bool> crateApiVaultExists({required String vaultDir}) async => true;
  @override
  Future<bool> crateApiVaultHasRecoveryCode({required String vaultDir}) async => false;
  @override
  Future<int> crateApiPasswordMinChars() async => 8;
  @override
  Future<String> crateApiVaultName() async => 'vault';
  @override
  Future<bool> crateApiSyncRebuild() async => false;
  @override
  Future<List<FfiMemo>> crateApiMemoList() async => [];
  @override
  Future<List<FfiMemo>> crateApiMemosInGroup({required String groupId}) async => [];
  @override
  Future<List<FfiGroup>> crateApiGroupList() async => [];
  @override
  Future<List<FfiGroup>> crateApiGroupChildren({required String parentId}) async => [];
  @override
  Future<void> crateApiDiagLog({required String message}) async {}

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  final vault = _Vault();
  setUpAll(() {
    RustLib.initMock(api: vault);
    TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
  });

  Future<void> settle(WidgetTester tester) async {
    for (var i = 0; i < 8; i++) {
      await tester.pump(const Duration(milliseconds: 100));
    }
  }

  /// Takes the app down, so that its merge timer does not outlive the test.
  Future<void> finish(WidgetTester tester) async {
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await settle(tester);
    await tester.pumpWidget(const SizedBox());
  }

  Future<void> start(WidgetTester tester) async {
    vault
      ..open = false
      ..opened = 0;
    FlutterSecureStorage.setMockInitialValues({
      'vault_key': 'AAAA',
      'vault_key_expires_at': '${DateTime.now().add(const Duration(days: 1)).millisecondsSinceEpoch}',
    });
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await tester.pumpWidget(YmemoApp(
      strings: _Strings(),
      sync: SyncController(const SyncPaths(homeDir: '/nowhere', vaultDir: '/tmp/ymemo-lock-test')),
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
          keepVersionsDays: 30,
          wifiOnlySync: false,
          lastUpdateCheck: 0,
          defaultColor: '',
        ),
      ),
      cacheDbPath: '',
    ));
    await settle(tester);
    expect(find.byType(MemoListScreen), findsOneWidget);
  }

  void leave(WidgetTester tester) {
    for (final s in [AppLifecycleState.inactive, AppLifecycleState.hidden, AppLifecycleState.paused]) {
      tester.binding.handleAppLifecycleStateChanged(s);
    }
  }

  void comeBack(WidgetTester tester) {
    for (final s in [AppLifecycleState.hidden, AppLifecycleState.inactive, AppLifecycleState.resumed]) {
      tester.binding.handleAppLifecycleStateChanged(s);
    }
  }

  testWidgets('left and back within the days, it opens by itself', (tester) async {
    await start(tester);
    leave(tester);
    await settle(tester);
    expect(vault.open, isFalse);
    comeBack(tester);
    await settle(tester);
    expect(vault.open, isTrue);
    expect(find.byType(MemoListScreen), findsOneWidget);
    await finish(tester);
  });

  testWidgets('back before the close has ended, it still ends up open', (tester) async {
    await start(tester);
    leave(tester);
    await tester.pump(const Duration(milliseconds: 10));
    comeBack(tester);
    await settle(tester);
    expect((vault.open, vault.opened), (true, 2));
    expect(find.byType(MemoListScreen), findsOneWidget);
    // And left again while it is opening, it ends up closed.
    leave(tester);
    await settle(tester);
    comeBack(tester);
    await tester.pump(const Duration(milliseconds: 10));
    leave(tester);
    await settle(tester);
    expect(vault.open, isFalse);
    await finish(tester);
  });

  testWidgets('with the days over it asks for the password', (tester) async {
    await start(tester);
    leave(tester);
    await settle(tester);
    await const SessionStore().clear();
    comeBack(tester);
    await settle(tester);
    expect(vault.open, isFalse);
    expect(find.byType(LockScreen), findsOneWidget);
    await finish(tester);
  });

  testWidgets('the lock button still means the password', (tester) async {
    await start(tester);
    tester.widget<MemoListScreen>(find.byType(MemoListScreen)).onLock();
    await settle(tester);
    leave(tester);
    await settle(tester);
    comeBack(tester);
    await settle(tester);
    expect(vault.open, isFalse);
    expect(find.byType(LockScreen), findsOneWidget);
    await finish(tester);
  });

  testWidgets('a broken keystore keeps neither the lock button nor the start', (tester) async {
    await start(tester);
    FlutterSecureStorage.setMockInitialValues(_BrokenKeystore());
    tester.widget<MemoListScreen>(find.byType(MemoListScreen)).onLock();
    await settle(tester);
    expect(vault.open, isFalse);
    expect(find.byType(LockScreen), findsOneWidget);
    // Not "opening" for good either.
    expect(await const SessionStore().read(), isNull);
    await finish(tester);
  });

  testWidgets('a camera trip that took too long keeps the vault within the days', (tester) async {
    await start(tester);
    await Errand.onOverdue!();
    await settle(tester);
    expect((vault.open, vault.opened), (true, 1));
    await const SessionStore().clear();
    final overdue = Errand.onOverdue!();
    await settle(tester);
    await overdue;
    expect(vault.open, isFalse);
    await finish(tester);
  });

  testWidgets('a new recovery code stays up until it is acknowledged', (tester) async {
    await start(tester);
    showRecoveryCode(tester.element(find.byType(MemoListScreen)), _Strings(), 'AAAA-BBBB');
    await settle(tester);
    leave(tester);
    await settle(tester);
    expect(vault.open, isFalse);
    comeBack(tester);
    await settle(tester);
    expect(find.text('AAAA-BBBB'), findsOneWidget);
    await tester.tap(find.text(_Strings().recoveryAck));
    await settle(tester);
    expect(vault.open, isTrue);
    expect(find.byType(MemoListScreen), findsOneWidget);
    expect(find.text('AAAA-BBBB'), findsNothing);
    await finish(tester);
  });
}
