import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart' show PlatformInt64;
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/home_widgets.dart';
import 'package:ymemo_mobile/screens/memo_edit_screen.dart';
import 'package:ymemo_mobile/screens/memo_list_screen.dart';
import 'package:ymemo_mobile/settings.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';
import 'package:ymemo_mobile/sync.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

/// A vault that takes writing but has no room for a photo.
class _Vault implements RustLibApi {
  final bodies = <String, String>{};
  bool full = false;

  @override
  Future<String> crateApiMemoUpsert({String? id, required String title, required String body}) async {
    if (full) throw const FileSystemException('disk full');
    id ??= 'm${bodies.length}';
    bodies[id] = body;
    return id;
  }

  @override
  Future<bool> crateApiMemoDiscardIfBlank({required String id}) async {
    if (bodies[id] != '') return false;
    bodies.remove(id);
    return true;
  }

  @override
  Future<FfiAttachment> crateApiAttachmentAdd({
    required String memoId,
    required List<int> data,
    required String name,
    required String mime,
    required PlatformInt64 widthPx,
    required PlatformInt64 heightPx,
  }) async =>
      throw const FileSystemException('disk full');

  @override
  Future<String> crateApiVaultName() async => 'vault';
  @override
  Future<bool> crateApiSyncRebuild() async => false;
  @override
  Future<List<FfiMemo>> crateApiMemoList() async => [
        for (final MapEntry(:key, :value) in bodies.entries)
          FfiMemo(
              id: key,
              title: '',
              body: value,
              color: 'yellow',
              opacity: 100,
              groupId: '',
              hasPhoto: false, hasFile: false, markdown: false,
              createdAt: 0,
              updatedAt: 0),
      ];
  @override
  Future<List<FfiMemo>> crateApiMemosInGroup({required String groupId}) async => [];
  @override
  Future<List<FfiGroup>> crateApiGroupList() async => [];
  @override
  Future<List<FfiGroup>> crateApiGroupChildren({required String parentId}) async => [];
  @override
  Future<List<FfiAttachment>> crateApiAttachmentList({required String memoId}) async => [];
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  final vault = _Vault();
  const channel = MethodChannel('dev.ymemo/native');
  setUpAll(() => RustLib.initMock(api: vault));
  setUp(() => vault.bodies.clear());

  Future<void> settle(WidgetTester tester) async {
    for (var i = 0; i < 12; i++) {
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 10)));
      await tester.pump(const Duration(milliseconds: 100));
    }
  }

  Future<void> share(WidgetTester tester, Map<String, String> what) =>
      tester.binding.defaultBinaryMessenger.handlePlatformMessage(
        channel.name,
        channel.codec.encodeMethodCall(MethodCall('widgetAction', {'action': 'share', ...what})),
        (_) {},
      );

  Future<void> unlock(WidgetTester tester) async {
    await tester.pumpWidget(MaterialApp(
      home: MemoListScreen(
        onLock: () async {},
        onLanguageChanged: (_) async {},
        strings: _Strings(),
        sync: SyncController(const SyncPaths(homeDir: '/nowhere', vaultDir: '/tmp/ymemo-share-test')),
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
            defaultColor: 'yellow',
          ),
        ),
      ),
    ));
    await settle(tester);
  }

  testWidgets('everything shared while the app was locked is kept', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (_) async => null);
    await startWidgetRequests();
    await share(tester, {'text': 'first'});
    await share(tester, {'text': 'second'});
    await unlock(tester);
    expect(vault.bodies.values, ['first', 'second']);
    expect(find.byType(MemoEditScreen), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('a shared picture that cannot be attached leaves no empty memo', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (_) async => null);
    final file = File('${Directory.systemTemp.path}/ymemo-shared-picture')
      ..writeAsBytesSync(Uint8List(8));
    await startWidgetRequests();
    await share(tester, {'file': file.path, 'mime': 'image/png'});
    await unlock(tester);
    expect(vault.bodies, isEmpty);
    expect(find.textContaining('disk full'), findsOneWidget);
    expect(file.existsSync(), isFalse);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('an editor that cannot be saved stays open, and what was shared then is kept',
      (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (_) async => null);
    await startWidgetRequests();
    await share(tester, {'text': 'first'});
    await unlock(tester);
    vault.full = true;
    addTearDown(() => vault.full = false);
    await tester.enterText(find.text('first'), 'first, and more');
    await share(tester, {'text': 'second'});
    await settle(tester);
    expect(find.text('first, and more'), findsOneWidget);

    vault.full = false;
    await share(tester, {'text': 'third'});
    await settle(tester);
    expect(vault.bodies.values, ['first, and more', 'second', 'third']);
    await tester.pumpWidget(const SizedBox());
  });
}
