import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/ui_util.dart';

void main() {
  testWidgets('a sentence wraps between Korean words and is read out as written', (tester) async {
    const said = '다른 기기가 보낸 변경 내용을 확인하는 간격입니다.';
    expect(keepWords('Wi-Fi에서 새 글'), 'Wi-Fi\u2060에\u2060서 새 글');
    expect(keepWords('Lock now'), 'Lock now');
    await tester.pumpWidget(const MaterialApp(home: Prose(said)));
    expect(find.bySemanticsLabel(said), findsOneWidget);
  });
}
