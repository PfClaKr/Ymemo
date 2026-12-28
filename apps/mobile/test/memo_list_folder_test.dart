import 'dart:io';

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

const _dir = '/tmp/ymemo-folder-test';

/// A vault with folders and nothing else, changed by "another device".
class _Vault implements RustLibApi {
  final folders = <String, String>{'w': 'Work'};
  final memos = <FfiMemo>[];
  int reads = 0;
  bool closed = false;
  bool arrived = false;

  /// Every change to a real vault is a record in a log, which is what the list goes by.
  void change(void Function() how) {
    how();
    File('$_dir/logs/other.ymlog').writeAsStringSync('x', mode: FileMode.append);
  }

  List<FfiGroup> get _all => [
        for (final e in folders.entries)
          FfiGroup(
              id: e.key, name: e.value, parentId: '', color: 'yellow', createdAt: 0, updatedAt: 0)
      ];

  @override
  Future<String> crateApiVaultName() async => 'vault';
  @override
  Future<bool> crateApiSyncRebuild() async {
    final merged = arrived;
    arrived = false;
    return merged;
  }

  @override
  Future<List<FfiAttachment>> crateApiAttachmentList({required String memoId}) async => [];
  @override
  Future<String> crateApiMemoUpsert(
      {String? id, required String title, required String body}) async {
    change(() => memos[0] = _memo(body));
    return 'a';
  }
  @override
  Future<void> crateApiGroupDelete({required String id}) async => folders.remove(id);
  @override
  Future<List<FfiMemo>> crateApiMemoList() async {
    reads++;
    return [...memos];
  }

  @override
  Future<void> crateApiGroupRename({required String id, required String name}) async =>
      folders[id] = name;
  @override
  Future<List<FfiMemo>> crateApiMemosInGroup({required String groupId}) async =>
      groupId.isEmpty ? [...memos] : [];
  @override
  Future<List<FfiGroup>> crateApiGroupList() async => _all;
  @override
  Future<List<FfiGroup>> crateApiGroupChildren({required String parentId}) async =>
      closed ? throw StateError('no vault') : (parentId.isEmpty ? _all : []);
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

FfiMemo _memo(String body) => FfiMemo(
    id: 'a',
    title: '',
    body: body,
    color: 'yellow',
    opacity: 100,
    groupId: '',
    hasPhoto: false, hasFile: false, markdown: false,
    createdAt: 0,
    updatedAt: 0);

Widget _app() => MaterialApp(
  home: MemoListScreen(
    strings: _Strings(),
    sync:
        SyncController(const SyncPaths(homeDir: '/nowhere', vaultDir: _dir)),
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
);

void main() {
  final vault = _Vault();
  RustLib.initMock(api: vault);
  setUp(() => Directory('$_dir/logs').createSync(recursive: true));
  tearDown(() => Directory(_dir).deleteSync(recursive: true));

  testWidgets('an open folder follows its rename, and closes when it is deleted elsewhere',
      (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
    await tester.pumpWidget(_app());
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

    vault.change(() => vault.folders['w'] = 'Office');
    await settle(const Duration(seconds: 15));
    expect(find.text('Office'), findsOneWidget);

    vault.change(vault.folders.clear);
    await settle(const Duration(seconds: 15));
    expect(inFolder, findsNothing);
    expect(find.text('Office'), findsNothing);

    vault.change(() => vault.folders['n'] = 'New');
    await settle(const Duration(seconds: 15));
    expect(find.text('New'), findsOneWidget);
    // Nothing moves from here on, so no tick reads the memos again.
    final reads = vault.reads;
    for (var i = 0; i < 4; i++) {
      await settle(const Duration(seconds: 15));
    }
    expect(vault.reads, reads);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('writing in a memo does not read the list behind it until it shows again',
      (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
    vault.folders.clear();
    vault.memos.add(_memo('milk'));
    Future<void> settle([Duration by = const Duration(milliseconds: 100)]) async {
      await tester.pump(by);
      for (var i = 0; i < 10; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
    }

    await tester.pumpWidget(_app());
    await settle();
    await tester.tap(find.text('milk'));
    await settle();
    final body = find.byType(TextField).last;
    await tester.enterText(body, 'milk and eggs');
    await settle(const Duration(seconds: 16));
    final reads = vault.reads;
    for (final more in ['!', '!!', '!!!']) {
      await tester.enterText(body, 'milk and eggs$more');
      await settle(const Duration(seconds: 16));
    }
    expect(vault.memos.single.body, 'milk and eggs!!!');
    expect(vault.reads, reads);

    // What another device wrote still comes in.
    vault.change(() => vault.memos[0] = _memo('milk and eggs!!! tea'));
    vault.arrived = true;
    await settle(const Duration(seconds: 16));
    expect(find.text('milk and eggs!!! tea'), findsOneWidget);

    await tester.tap(find.byIcon(Icons.check));
    await settle();
    await settle();
    expect(find.byType(TextField), findsOneWidget); // the find box
    expect(find.text('milk and eggs!!! tea'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    vault.memos.clear();
  });

  testWidgets('coming back to a list the lock has closed under it is no error', (tester) async {
    vault.folders['w'] = 'Work';
    await tester.pumpWidget(_app());
    await tester.pump(const Duration(milliseconds: 500));
    await tester.tap(find.text('Work'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    vault.closed = true;
    addTearDown(() => vault.closed = false);
    await tester.tap(find.byType(BackButton));
    await tester.pump(const Duration(milliseconds: 500));
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('every row of the long-press menu can be reached on a phone held sideways',
      (tester) async {
    tester.view.physicalSize = const Size(740, 340);
    tester.view.padding = const FakeViewPadding(left: 40);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    vault.folders
      ..clear()
      ..['w'] = 'Work';
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
    await tester.pumpWidget(_app());
    await tester.pump(const Duration(milliseconds: 500));
    await tester.longPress(find.text('Work'));
    await tester.pump(const Duration(milliseconds: 500));
    await tester.pump(const Duration(milliseconds: 500));

    // Nor is a row under the camera at the side.
    expect(tester.getRect(find.byType(ListTile).first).left, greaterThanOrEqualTo(40));
    final delete = find.byIcon(Icons.delete_outline);
    await tester.ensureVisible(delete);
    await tester.pump();
    expect(delete.hitTestable(), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('a result names its folder, and back ends the search before it leaves',
      (tester) async {
    vault.folders
      ..clear()
      ..['w'] = 'Work';
    vault.memos.add(const FfiMemo(
        id: 'm', title: '', body: 'quarterly plan', color: 'yellow', opacity: 100, groupId: 'w',
        hasPhoto: false, hasFile: false, markdown: false, createdAt: 0, updatedAt: 0));
    addTearDown(vault.memos.clear);
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
    await tester.pumpWidget(_app());
    Future<void> settle() async {
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
    }

    await settle();
    await tester.enterText(find.byType(TextField), 'quarterly');
    await settle();
    // The folder itself does not match, so this is the result saying where it is.
    expect(find.text('Work'), findsOneWidget);
    expect(find.byIcon(Icons.folder_outlined), findsOneWidget);

    // Handled here rather than handed to the system, which would close the app.
    expect(await tester.binding.handlePopRoute(), isTrue);
    await settle();
    expect(tester.widget<TextField>(find.byType(TextField)).controller!.text, isEmpty);
    expect(find.byIcon(Icons.folder_outlined), findsNothing);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('a tag gathers the memos that carry it, from every folder', (tester) async {
    vault.folders
      ..clear()
      ..['w'] = 'Work';
    FfiMemo memo(String id, String body, String folder) => FfiMemo(
        id: id, title: '', body: body, color: 'yellow', opacity: 100, groupId: folder,
        hasPhoto: false, hasFile: id == 'm', markdown: false, createdAt: 0, updatedAt: 0);
    vault.memos.addAll([memo('m', 'plan\n#work', 'w'), memo('n', 'also #work', ''), memo('o', 'work', '')]);
    addTearDown(vault.memos.clear);
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
    await tester.pumpWidget(_app());
    Future<void> settle() async {
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
    }

    await settle();
    final chip = find.widgetWithText(ChoiceChip, '#work');
    await tester.tap(chip);
    await settle();
    expect(tester.widget<ChoiceChip>(chip).selected, isTrue);
    expect(find.byType(Dismissible), findsNWidgets(2));
    expect(find.byIcon(Icons.attach_file), findsOneWidget);
    // Again, and it is let go of.
    await tester.tap(chip);
    await settle();
    expect(tester.widget<TextField>(find.byType(TextField)).controller!.text, isEmpty);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('a folder is renamed from inside, but not to nothing', (tester) async {
    vault.folders
      ..clear()
      ..['w'] = 'Work';
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
    await tester.pumpWidget(_app());
    Future<void> settle() async {
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
    }

    await settle();
    await tester.tap(find.text('Work'));
    await settle();
    await tester.tap(find.text('Work'));
    await settle();
    Finder inDialog(Type type) =>
        find.descendant(of: find.byType(AlertDialog), matching: find.byType(type));
    final field = inDialog(TextField);
    final ok = inDialog(FilledButton);
    await tester.enterText(field, '  ');
    await tester.pump();
    expect(tester.widget<FilledButton>(ok).onPressed, isNull);
    await tester.enterText(field, 'Office');
    await tester.pump();
    await tester.tap(ok);
    await settle();
    expect(vault.folders['w'], 'Office');
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('the undo offer goes away on its own', (tester) async {
    vault.folders
      ..clear()
      ..['w'] = 'Work';
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async => null);
    await tester.pumpWidget(_app());
    Future<void> settle() async {
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
    }

    await settle();
    await tester.longPress(find.text('Work'));
    await settle();
    await tester.tap(find.byIcon(Icons.delete_outline));
    await settle();
    expect(find.byType(SnackBarAction), findsOneWidget);
    await tester.pump(const Duration(seconds: 7));
    await settle();
    expect(find.byType(SnackBarAction), findsNothing);
    await tester.pumpWidget(const SizedBox());
  });
}
