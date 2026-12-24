import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/screens/memo_list_screen.dart';
import 'package:ymemo_mobile/settings.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';
import 'package:ymemo_mobile/sync.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

/// A vault with folders and nothing else, changed by "another device".
class _Vault implements RustLibApi {
  final folders = <String, String>{'w': 'Work'};

  List<FfiGroup> get _all => [
        for (final e in folders.entries)
          FfiGroup(
              id: e.key, name: e.value, parentId: '', color: 'yellow', createdAt: 0, updatedAt: 0)
      ];

  @override
  Future<String> crateApiVaultName() async => 'vault';
  @override
  Future<void> crateApiSyncRebuild() async {}
  @override
  Future<List<FfiMemo>> crateApiMemoList() async => [];
  @override
  Future<List<FfiMemo>> crateApiMemosInGroup({required String groupId}) async => [];
  @override
  Future<List<FfiGroup>> crateApiGroupList() async => _all;
  @override
  Future<List<FfiGroup>> crateApiGroupChildren({required String parentId}) async =>
      parentId.isEmpty ? _all : [];
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  testWidgets('an open folder follows its rename, and closes when it is deleted elsewhere',
      (tester) async {
    final vault = _Vault();
    RustLib.initMock(api: vault);
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
    await tester.pumpWidget(MaterialApp(
      home: MemoListScreen(
        strings: _Strings(),
        sync:
            SyncController(const SyncPaths(homeDir: '/nowhere', vaultDir: '/tmp/ymemo-folder-test')),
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
        onLock: () async {},
        onLanguageChanged: (_) async {},
      ),
    ));
    Future<void> settle([Duration by = const Duration(milliseconds: 100)]) async {
      await tester.pump(by);
      for (var i = 0; i < 6; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
    }

    final inFolder = find.byType(BackButton);
    await settle();
    await tester.tap(find.text('Work'));
    await settle();
    expect(inFolder, findsOneWidget);

    vault.folders['w'] = 'Office';
    await settle(const Duration(seconds: 15));
    expect(find.text('Office'), findsOneWidget);

    vault.folders.clear();
    await settle(const Duration(seconds: 15));
    expect(inFolder, findsNothing);
    expect(find.text('Office'), findsNothing);
    await tester.pumpWidget(const SizedBox());
  });
}
