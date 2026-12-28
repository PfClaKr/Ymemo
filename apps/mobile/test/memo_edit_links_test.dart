import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/screens/memo_edit_screen.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';
import 'package:ymemo_mobile/widgets/read_view.dart';

class _Strings implements FfiStrings {
  @override
  String get memoLinkMissing => 'no {name}';
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

FfiMemo _memo(String id, String title, String body, {bool markdown = false}) => FfiMemo(
    id: id,
    title: title,
    body: body,
    color: 'yellow',
    opacity: 100,
    groupId: '',
    hasPhoto: false,
    hasFile: false,
    markdown: markdown,
    createdAt: 0,
    updatedAt: 0);

class _Vault implements RustLibApi {
  final memos = <String, FfiMemo>{};
  List<FfiFile> files = [];

  @override
  Future<List<FfiMemo>> crateApiMemoList() async => memos.values.toList();
  @override
  Future<String> crateApiMemoUpsert(
      {String? id, required String title, required String body}) async {
    memos[id!] = _memo(id, title, body, markdown: memos[id]!.markdown);
    return id;
  }

  @override
  Future<void> crateApiMemoSetMarkdown({required String id, required bool markdown}) async {
    final m = memos[id]!;
    memos[id] = _memo(id, m.title, m.body, markdown: markdown);
  }

  @override
  Future<List<FfiAttachment>> crateApiAttachmentList({required String memoId}) async => [];
  @override
  Future<List<FfiFile>> crateApiFileList({required String memoId}) async => files;
  @override
  Future<void> crateApiFileRemove({required String id}) async => files = [];
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  final vault = _Vault();
  setUpAll(() => RustLib.initMock(api: vault));
  final opened = <Object?>[];
  setUp(() {
    vault.files = [];
    vault.memos
      ..clear()
      ..['b'] = _memo('b', 'Other', 'the other one');
    opened.clear();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async {
      if (call.method == 'openUrl') opened.add(call.arguments);
      return true;
    });
  });

  final field = find.byType(TextField).last;
  TextEditingController body(WidgetTester tester) => tester.widget<TextField>(field).controller!;

  /// Opens a memo over a page that keeps what the editor leaves with.
  Future<List<String?>> open(WidgetTester tester, String text, {bool markdown = false}) async {
    vault.memos['a'] = _memo('a', 't', text, markdown: markdown);
    final left = <String?>[];
    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () async => left.add(await Navigator.of(context).push<String>(
              MaterialPageRoute(
                  builder: (_) => MemoEditScreen(
                      strings: _Strings(),
                      id: 'a',
                      title: 't',
                      body: text,
                      color: 'yellow',
                      markdown: markdown)))),
          child: const Text('open'),
        ),
      ),
    ));
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    return left;
  }

  /// Taps the letter at [offset] of the field.
  Future<void> tapLetter(WidgetTester tester, int offset) async {
    final state = tester.state<EditableTextState>(
        find.descendant(of: field, matching: find.byType(EditableText)));
    final render = state.renderEditable;
    final box = render
        .getBoxesForSelection(TextSelection(baseOffset: offset, extentOffset: offset + 1))
        .first;
    await tester.tapAt(render.localToGlobal(box.toRect().center));
    await tester.pumpAndSettle();
  }

  testWidgets('a link opens while the memo is read, and takes the caret while written in',
      (tester) async {
    await open(tester, 'see https://a.com/x now');
    await tapLetter(tester, 8);
    expect(opened, ['https://a.com/x']);
    expect(tester.widget<TextField>(field).focusNode!.hasFocus, isFalse);

    // Beside the link is the field's, as ever.
    await tapLetter(tester, 1);
    expect(tester.widget<TextField>(field).focusNode!.hasFocus, isTrue);
    await tapLetter(tester, 8);
    expect(opened, hasLength(1));
    expect(tester.takeException(), isNull);
  });

  testWidgets('a memo link opens that memo and back returns', (tester) async {
    await open(tester, 'go [[other]] or [[none]]');
    await tapLetter(tester, 19);
    expect(find.text('no none'), findsOneWidget);
    await tapLetter(tester, 6);
    expect(body(tester).text, 'the other one');
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(body(tester).text, 'go [[other]] or [[none]]');
    // What is typed after that is still saved on the way out.
    await tester.enterText(field, 'changed');
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(vault.memos['a']!.body, 'changed');
  });

  testWidgets('a tag leaves for the list', (tester) async {
    final left = await open(tester, 'about #work');
    await tapLetter(tester, 8);
    expect(left, ['#work']);
  });

  testWidgets('a name is offered after [[ and put in whole', (tester) async {
    await open(tester, 'x');
    await tester.enterText(field, 'to [[ot');
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ActionChip, 'Other'));
    await tester.pumpAndSettle();
    expect(body(tester).text, 'to [[Other]]');
    expect(body(tester).selection.baseOffset, 12);
    expect(find.byType(ActionChip), findsNothing);
  });

  testWidgets('a table is drawn while read and is text while written in', (tester) async {
    const text = 'before\n| a | b |\n|---|:-:|\n| **1** | https://a.com |\nafter';
    await open(tester, text, markdown: true);
    expect(find.byType(ReadView), findsOneWidget);
    expect(find.byType(Table), findsOneWidget);
    expect(find.text('1', findRichText: true), findsOneWidget);
    expect(field, findsOneWidget); // the title: the field is there but not on stage

    await tester.tap(find.text('https://a.com', findRichText: true));
    await tester.pumpAndSettle();
    expect(opened, ['https://a.com']);

    await tester.tap(find.text('1', findRichText: true));
    await tester.pumpAndSettle();
    expect(find.byType(ReadView), findsNothing);
    expect(body(tester).text, text);
    expect(body(tester).selection.baseOffset, text.indexOf('| **1'));
  });

  testWidgets('the whole memo turns to markdown from the menu', (tester) async {
    await open(tester, '| a |\n|---|\n| b |');
    expect(find.byType(Table), findsNothing);
    await tester.tap(find.byIcon(Icons.more_vert));
    await tester.pumpAndSettle();
    await tester.tap(find.byIcon(Icons.check_box_outline_blank));
    await tester.pumpAndSettle();
    expect(vault.memos['a']!.markdown, isTrue);
    expect(find.byType(Table), findsOneWidget);
  });

  testWidgets('a file is listed, and taken off with a way back', (tester) async {
    vault.files = [
      const FfiFile(
          id: 'f', memoId: 'a', hash: 'h', name: 'plan.pdf', safeName: 'plan.pdf', size: 12000, missing: false)
    ];
    await open(tester, 'x');
    expect(find.text('plan.pdf'), findsOneWidget);
    expect(find.text('12 KB'), findsOneWidget);
    await tester.tap(find.byType(PopupMenuButton<bool>));
    await tester.pumpAndSettle();
    await tester.tap(find.byType(PopupMenuItem<bool>).last);
    await tester.pumpAndSettle();
    expect(find.text('plan.pdf'), findsNothing);
    expect(find.byType(SnackBarAction), findsOneWidget);
  });
}
