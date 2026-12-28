import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/screens/memo_edit_screen.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';
import 'package:ymemo_mobile/text_merge.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

/// One memo with one photo standing in its writing, kept the way the core keeps it.
class _Vault implements RustLibApi {
  String body = '';
  FfiAttachment? photo;
  int removals = 0;

  @override
  Future<List<FfiMemo>> crateApiMemoList() async => [
        FfiMemo(
          id: 'a',
          title: 't',
          body: body,
          color: 'yellow',
          opacity: 100,
          groupId: '',
          hasPhoto: true, hasFile: false, markdown: false,
          createdAt: 0,
          updatedAt: 0,
        )
      ];

  @override
  Future<String> crateApiMemoUpsert({String? id, required String title, required String body}) async {
    this.body = body;
    return 'a';
  }

  @override
  Future<List<FfiAttachment>> crateApiAttachmentList({required String memoId}) async =>
      [if (photo != null) photo!];
  @override
  Future<bool> crateApiAttachmentHasBlob({required String hash}) async => true;
  @override
  Future<Uint8List> crateApiAttachmentBytes({required String hash}) async => base64Decode(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==');

  void put({required int width}) => photo = FfiAttachment(
        id: 'p',
        memoId: 'a',
        hash: 'h',
        name: 'p.png',
        mime: 'image/png',
        widthPx: 100,
        heightPx: 100,
        widthEmMilli: width,
        xPermille: 0,
        yPermille: 0,
        mode: FfiPhotoMode.inWriting,
        anchorLine: 1,
        createdAt: 0,
      );

  @override
  Future<void> crateApiAttachmentSetLayout(
          {required String id,
          required int xPermille,
          required int yPermille,
          required int widthEmMilli}) async =>
      put(width: widthEmMilli);

  @override
  Future<String> crateApiAttachmentPlaceInWriting(
      {required String id, required int afterLine, required int rows}) async {
    final lines = body.split('\n');
    lines.replaceRange(afterLine, afterLine + blankLinesAt(body, afterLine), List.filled(rows, ''));
    return body = lines.join('\n');
  }

  @override
  Future<String> crateApiAttachmentRemove({required String id}) async {
    removals++;
    if (photo == null) return '';
    photo = null;
    final lines = body.split('\n');
    lines.removeRange(1, 1 + blankLinesAt(body, 1));
    return body = lines.join('\n');
  }

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  final vault = _Vault();
  setUpAll(() => RustLib.initMock(api: vault));

  final body = find.byType(TextField).last;
  String shown(WidgetTester tester) => tester.widget<TextField>(body).controller!.text;

  /// Opens the memo and taps the photo, which shows its handles.
  Future<void> open(WidgetTester tester) async {
    vault
      ..body = 'one\n\n\n\ntwo'
      ..removals = 0
      ..put(width: 4000);
    await tester.pumpWidget(MaterialApp(
      home: MemoEditScreen(
          strings: _Strings(), id: 'a', title: 't', body: vault.body, color: 'yellow'),
    ));
    await tester.pump();
    await tester.pump();
    await tester.tap(find.byType(Image));
    await tester.pump();
  }

  Future<void> settle(WidgetTester tester) async {
    for (var i = 0; i < 20; i++) {
      await tester.pump(const Duration(milliseconds: 100));
    }
  }

  testWidgets('a photo in the writing scrolls with its words', (tester) async {
    vault
      ..body = 'one\n\n\n\n${List.filled(200, 'more').join('\n')}'
      ..put(width: 4000);
    await tester.pumpWidget(MaterialApp(
      home: MemoEditScreen(
          strings: _Strings(), id: 'a', title: 't', body: vault.body, color: 'yellow'),
    ));
    await tester.pump();
    await tester.pump();
    final top = tester.getTopLeft(find.byType(Image)).dy;
    tester.widget<TextField>(body).scrollController!.jumpTo(30);
    await tester.pump();
    expect(tester.getTopLeft(find.byType(Image)).dy, top - 30);

    // A finger on the photo scrolls the note too: a tall one left nowhere else to do it from.
    await tester.drag(find.byType(Image), const Offset(0, -60));
    await tester.pump();
    expect(tester.widget<TextField>(body).scrollController!.offset, greaterThan(60));
  });

  testWidgets('a double tap on the remove button leaves the writing alone', (tester) async {
    await open(tester);
    await tester.tap(find.byIcon(Icons.close));
    await tester.tap(find.byIcon(Icons.close));
    await settle(tester);
    expect(shown(tester), 'one\ntwo');
    expect(vault.body, 'one\ntwo');
    expect(vault.removals, 1);
    expect(find.byType(SnackBarAction), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('a photo made larger pushes the words down, and smaller lets them back up',
      (tester) async {
    await open(tester);
    int room() => blankLinesAt(vault.body, 1);
    final before = room();
    await tester.drag(find.byIcon(Icons.open_in_full), const Offset(150, 0));
    await settle(tester);
    final photo = tester.getRect(find.byType(Image));
    final line = tester.widget<TextField>(body).style!;
    expect(room() * line.fontSize! * (line.height ?? 1), greaterThan(photo.height * 0.7));
    expect(room(), greaterThan(before));
    expect(shown(tester), vault.body);
    expect(vault.body.replaceAll('\n', ''), 'onetwo');

    final large = room();
    await tester.drag(find.byIcon(Icons.open_in_full), const Offset(-100, 0));
    await settle(tester);
    expect(room(), lessThan(large));
    expect(vault.body.replaceAll('\n', ''), 'onetwo');
    await tester.pumpWidget(const SizedBox());
  });
}
