import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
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
  Future<List<FfiAttachment>> crateApiAttachmentList({required String memoId}) async => [];
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  setUpAll(() => RustLib.initMock(api: _Vault()));

  testWidgets('a note is clear of the camera at the side of a phone held sideways',
      (tester) async {
    tester.view
      ..physicalSize = const Size(740, 360)
      ..devicePixelRatio = 1
      ..padding = const FakeViewPadding(left: 40, right: 48);
    addTearDown(tester.view.reset);
    await tester.pumpWidget(MaterialApp(
      home: MemoEditScreen(
          strings: _Strings(), id: 'a', title: 'title', body: 'one', color: 'yellow'),
    ));
    await tester.pump();
    final body = tester.getRect(find.widgetWithText(TextField, 'one'));
    expect(body.left, greaterThanOrEqualTo(40));
    expect(body.right, lessThanOrEqualTo(740 - 48));
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('what is typed can be seen on a phone held sideways', (tester) async {
    tester.view
      ..physicalSize = const Size(740, 360)
      ..devicePixelRatio = 1
      ..padding = const FakeViewPadding(top: 24)
      ..viewInsets = const FakeViewPadding(bottom: 200);
    addTearDown(tester.view.reset);
    await tester.pumpWidget(MaterialApp(
      home: MemoEditScreen(
          strings: _Strings(), id: 'a', title: 'title', body: 'one\ntwo', color: 'yellow'),
    ));
    await tester.pump();
    final title = find.widgetWithText(TextField, 'title');
    final body = find.widgetWithText(TextField, 'one\ntwo');

    // The keyboard's own "next" key, from the title: it has to reach the body all the same.
    await tester.showKeyboard(title);
    await tester.testTextInput.receiveAction(TextInputAction.next);
    await tester.pump();
    expect(tester.getSize(body).height, greaterThan(48));
    expect(title, findsNothing);

    // The title is back, with what it said, as soon as the keyboard goes.
    tester.view.viewInsets = FakeViewPadding.zero;
    await tester.pump();
    expect(title, findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });
}
