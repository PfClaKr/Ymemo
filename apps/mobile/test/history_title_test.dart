import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/screens/history_screen.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => i.memberName.toString();
}

class _Vault implements RustLibApi {
  @override
  Future<List<FfiRevision>> crateApiMemoHistory({required String id}) async => [
        for (final (index, title) in ['Trip', 'Holiday', 'the same words'].indexed)
          FfiRevision(
              index: index, at: 0, device: '', kind: '$index', changed: '', title: title,
              body: 'the same words', color: 'yellow', restorable: true),
      ];
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  setUpAll(() => RustLib.initMock(api: _Vault()));

  testWidgets('a version that changed only the title shows which title it had', (tester) async {
    await tester.pumpWidget(MaterialApp(
      home: HistoryScreen(strings: _Strings(), memoId: 'm', title: 'now', color: 'yellow'),
    ));
    await tester.pumpAndSettle();
    // The versions first, not the writing of the newest one over them.
    expect(find.text('Trip'), findsNothing);
    await tester.tap(find.byType(ListTile).at(1));
    await tester.pumpAndSettle();
    expect(find.text('Holiday'), findsOneWidget);
    expect(find.text('Trip'), findsNothing);

    // Not twice over when the writing opens with it.
    await tester.tap(find.byType(ListTile).at(2));
    await tester.pumpAndSettle();
    expect(find.text('the same words'), findsOneWidget);
  });
}
