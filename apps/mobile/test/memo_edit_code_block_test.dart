import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/markdown_style.dart';
import 'package:ymemo_mobile/screens/memo_edit_screen.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

class _Vault implements RustLibApi {
  @override
  Future<List<FfiMemo>> crateApiMemoList() async => [];

  @override
  Future<String> crateApiMemoUpsert({String? id, required String title, required String body}) async =>
      'a';

  @override
  Future<void> crateApiMemoSetColor({required String id, required String color}) async {}

  @override
  Future<List<FfiAttachment>> crateApiAttachmentList({required String memoId}) async => [];

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  setUpAll(() => RustLib.initMock(api: _Vault()));

  testWidgets('the background of a code block follows what is typed', (tester) async {
    await tester.pumpWidget(MaterialApp(
      home: MemoEditScreen(
          strings: _Strings(), id: 'a', title: 't', body: 'words', color: 'yellow'),
    ));
    await tester.pump();
    CodeBlockPainter behind() => tester
        .widgetList<CustomPaint>(find.byType(CustomPaint))
        .map((p) => p.painter)
        .whereType<CodeBlockPainter>()
        .single;
    expect(behind().ranges, isEmpty);
    await tester.tap(find.byType(TextField).last);
    await tester.pump();
    const typed = 'words\n```rust\nfn main() {}\n```';
    await tester.enterText(find.byType(TextField).last, typed);
    await tester.pump();
    expect(behind().source, typed);
    expect(behind().ranges, hasLength(1));
    await tester.pump(const Duration(seconds: 1));
  });
}
