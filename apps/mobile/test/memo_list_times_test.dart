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
  String get timeNow => 'just now';
  @override
  String get timeMinutes => '{n} min';
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

/// One memo, last written almost a minute ago, that nothing changes.
class _Vault implements RustLibApi {
  final _memo = FfiMemo(
    id: 'a',
    title: 'list',
    body: '',
    color: 'yellow',
    opacity: 100,
    groupId: '',
    hasPhoto: false, hasFile: false, markdown: false,
    createdAt: 0,
    updatedAt: DateTime.now().millisecondsSinceEpoch - 55000,
  );

  @override
  Future<String> crateApiVaultName() async => 'vault';
  @override
  Future<bool> crateApiSyncRebuild() async => false;
  @override
  Future<List<FfiMemo>> crateApiMemoList() async => [_memo];
  @override
  Future<List<FfiMemo>> crateApiMemosInGroup({required String groupId}) async => [_memo];
  @override
  Future<List<FfiGroup>> crateApiGroupList() async => [];
  @override
  Future<List<FfiGroup>> crateApiGroupChildren({required String parentId}) async => [];
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  /// Nothing new in the vault meant nothing was drawn again, and "just now" stayed for days.
  testWidgets('the times in the list move on by themselves', (tester) async {
    RustLib.initMock(api: _Vault());
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
    await tester.pumpWidget(MaterialApp(
      home: MemoListScreen(
        strings: _Strings(),
        sync: SyncController(const SyncPaths(homeDir: '/nowhere', vaultDir: '/tmp/ymemo-times-test')),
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
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.text('just now'), findsOneWidget);
    // Real time, which the wording goes by; then the list's own minute.
    await tester.runAsync(() => Future<void>.delayed(const Duration(seconds: 6)));
    await tester.pump(const Duration(minutes: 1));
    await tester.pump();
    expect(find.text('1 min'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });
}
