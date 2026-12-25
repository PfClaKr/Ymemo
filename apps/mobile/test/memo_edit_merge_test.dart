import 'dart:async';

import 'package:flutter/material.dart';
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

  @override
  Future<void> crateApiMemoSetColor({required String id, required String color}) async {}

  @override
  Future<List<FfiAttachment>> crateApiAttachmentList({required String memoId}) async => [];

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  final vault = _Vault();
  setUpAll(() => RustLib.initMock(api: vault));
  setUp(vault.memos.clear);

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
}
