import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/palette.dart';
import 'package:ymemo_mobile/pending_edits.dart';
import 'package:ymemo_mobile/screens/memo_edit_screen.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';

/// Every string is its own name; the editor only shows them.
class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

/// The vault as the editor sees it: one map, written by the editor and by "another device".
class _Vault implements RustLibApi {
  final memos = <String, FfiMemo>{};
  int reads = 0;

  void put(String id, String title, String body, {String color = 'yellow'}) => memos[id] = FfiMemo(
        id: id,
        title: title,
        body: body,
        color: color,
        opacity: 100,
        groupId: '',
        hasPhoto: false,
        createdAt: 0,
        updatedAt: 0,
      );

  @override
  Future<List<FfiMemo>> crateApiMemoList() async {
    reads++;
    return memos.values.toList();
  }

  @override
  Future<String> crateApiMemoUpsert({String? id, required String title, required String body}) async {
    if (id != null && !memos.containsKey(id)) throw Exception('no memo $id');
    put(id ?? 'new', title, body);
    return id ?? 'new';
  }

  bool full = false;

  @override
  Future<void> crateApiMemoSetColor({required String id, required String color}) async {
    if (full) throw Exception('disk full');
  }

  /// The memos photos were put on.
  final photos = <String>[];

  @override
  Future<FfiAttachment> crateApiAttachmentAdd(
      {required String memoId,
      required List<int> data,
      required String name,
      required String mime,
      required int widthPx,
      required int heightPx}) async {
    if (!memos.containsKey(memoId)) throw Exception('no memo $memoId');
    photos.add(memoId);
    return FfiAttachment(
        id: 'p',
        memoId: memoId,
        hash: 'h',
        name: name,
        mime: mime,
        widthPx: 1,
        heightPx: 1,
        widthEmMilli: 4000,
        xPermille: 0,
        yPermille: 0,
        mode: FfiPhotoMode.float,
        anchorLine: 0,
        createdAt: 0);
  }

  @override
  Future<List<FfiAttachment>> crateApiAttachmentList({required String memoId}) async => [];

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  final vault = _Vault();
  setUpAll(() => RustLib.initMock(api: vault));
  setUp(() {
    vault.memos.clear();
    vault.full = false;
  });

  Future<void> open(WidgetTester tester) async {
    vault.put('a', 'list', 'milk\nbread');
    await tester.pumpWidget(MaterialApp(
      home: MemoEditScreen(
          strings: _Strings(), id: 'a', title: 'list', body: 'milk\nbread', color: 'yellow'),
    ));
    await tester.pump();
  }

  final body = find.byType(TextField).last;
  String shown(WidgetTester tester) => tester.widget<TextField>(body).controller!.text;

  testWidgets('a save keeps what another device wrote meanwhile', (tester) async {
    await open(tester);
    vault.put('a', 'list', 'eggs\nmilk\nbread');
    await tester.enterText(body, 'milk\nbread!');
    await tester.pump(const Duration(seconds: 1));
    expect(vault.memos['a']!.body, 'eggs\nmilk\nbread!');
    expect(shown(tester), 'eggs\nmilk\nbread!');
  });

  testWidgets('a merge shows in the open editor', (tester) async {
    await open(tester);
    vault.put('a', 'shopping', 'milk\nbread\ntea');
    vaultMerged.value++;
    await tester.pump();
    await tester.pump();
    expect(shown(tester), 'milk\nbread\ntea');
    expect(find.text('shopping'), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
  });

  testWidgets('saves read the memos again only after a merge', (tester) async {
    await open(tester);
    Future<void> type(String text) async {
      await tester.enterText(body, text);
      await tester.pump(const Duration(seconds: 1));
    }

    await type('milk\nbread!');
    vault.reads = 0;
    await type('milk\nbread!!');
    await type('milk\nbread!!!');
    expect(vault.reads, 0);

    // One that is still running, and writes after the save has looked.
    final merge = Completer<void>();
    final merged = OtherWrites.run(() => merge.future);
    await type('milk\nbread');
    vault.put('a', 'list', 'eggs\nmilk\nbread');
    await type('milk\nbread?');
    expect(vault.memos['a']!.body, 'eggs\nmilk\nbread?');
    vault.put('a', 'list', 'eggs\nmilk\nbread?\ntea');
    merge.complete();
    await merged;
    await type('eggs\nmilk\nbread??');
    expect(vault.memos['a']!.body, 'eggs\nmilk\nbread??\ntea');
  });

  testWidgets('words typed into a memo deleted elsewhere are kept', (tester) async {
    await open(tester);
    vault.memos.clear();
    await tester.enterText(body, 'milk\nbread!');
    await tester.pump(const Duration(seconds: 1));
    expect(vault.memos.values.single.body, 'milk\nbread!');
    // And it stays that one memo however often it is saved.
    await tester.enterText(body, 'milk');
    await tester.pump(const Duration(seconds: 1));
    expect(vault.memos.values.single.body, 'milk');
  });

  testWidgets('one deleted elsewhere and not touched here stays deleted', (tester) async {
    await open(tester);
    vault.memos.clear();
    await PendingEdits.flush(closing: true);
    expect(vault.memos, isEmpty);
  });

  testWidgets('the color another device gave the memo shows at once', (tester) async {
    await open(tester);
    Color? paper() => tester.widget<Scaffold>(find.byType(Scaffold)).backgroundColor;
    expect(paper(), paletteBg('yellow'));
    vault.put('a', 'list', 'milk\nbread', color: 'blue');
    vaultMerged.value++;
    await tester.pump();
    await tester.pump();
    expect(paper(), paletteBg('blue'));
  });

  testWidgets('deleting one whose words went to a new memo deletes the new one', (tester) async {
    String? deleted;
    vault.put('a', 'list', 'milk');
    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () async => deleted = await Navigator.of(context).push<String>(
              MaterialPageRoute(
                  builder: (_) => MemoEditScreen(
                      strings: _Strings(), id: 'a', title: 'list', body: 'milk', color: 'yellow'))),
          child: const Text('open'),
        ),
      ),
    ));
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    vault.memos.clear();
    await tester.enterText(body, 'milk!');
    await tester.pump(const Duration(seconds: 1));
    expect(vault.memos.keys, ['new']);
    await tester.tap(find.byType(PopupMenuButton<String>));
    await tester.pumpAndSettle();
    await tester.tap(find.text(_Strings().delete));
    await tester.pumpAndSettle();
    expect(deleted, 'new');
  });

  testWidgets('a color that was not stored does not stay on the paper', (tester) async {
    await open(tester);
    vault.full = true;
    await tester.tap(find.byTooltip(_Strings().color));
    await tester.pumpAndSettle();
    await tester.tap(find.bySemanticsLabel(_Strings().colorBlue));
    await tester.pumpAndSettle();
    expect(tester.widget<Scaffold>(find.byType(Scaffold)).backgroundColor, paletteBg('yellow'));
    expect(find.textContaining('disk full'), findsOneWidget);
  });

  testWidgets('a memo of photos alone opens without the keyboard, a new one with it',
      (tester) async {
    for (final isNew in [false, true]) {
      vault.put('a', '', '');
      await tester.pumpWidget(MaterialApp(
        key: ValueKey(isNew),
        home: MemoEditScreen(
            strings: _Strings(), id: 'a', title: '', body: '', color: 'yellow', isNew: isNew),
      ));
      await tester.pump();
      expect(tester.testTextInput.isVisible, isNew);
    }
  });

  testWidgets('a photo taken for a memo deleted meanwhile goes into a new one', (tester) async {
    final shot = File('${Directory.systemTemp.path}/ymemo-shot-test.jpg')
      ..writeAsBytesSync([0xff, 0xd8, 0xff]);
    addTearDown(shot.deleteSync);
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('plugins.flutter.io/image_picker'), (call) async {
      vault.memos.clear();
      return shot.path;
    });
    await open(tester);
    await tester.tap(find.byTooltip(_Strings().addPhoto));
    await tester.pumpAndSettle();
    await tester.runAsync(() async {
      await tester.tap(find.text(_Strings().photoCamera));
      for (var i = 0; i < 20 && vault.photos.isEmpty; i++) {
        await tester.pump(const Duration(milliseconds: 100));
        await Future<void>.delayed(const Duration(milliseconds: 50));
      }
    });
    expect(vault.photos, ['new']);
    expect(vault.memos['new']!.body, 'milk\nbread');
    await tester.pumpAndSettle();
  });
}
