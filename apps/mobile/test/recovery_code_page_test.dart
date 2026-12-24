import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/security.dart';
import 'package:ymemo_mobile/src/rust/api.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation invocation) =>
      invocation.memberName == #recoveryWarning ? '지금 적어두세요. 이 화면을 벗어나면 다시 볼 수 없습니다.' : '확인';
}

void main() {
  final strings = _Strings();

  // The page has no way out but its button, so the button has to be reachable on any screen.
  testWidgets('the recovery code page can be left on a phone held sideways', (tester) async {
    tester.view.physicalSize = const Size(640, 330);
    tester.view.devicePixelRatio = 1;
    tester.platformDispatcher.textScaleFactorTestValue = 1.5;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);

    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () => showRecoveryCode(context, strings, 'AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-GGGG'),
          child: const Text('open'),
        ),
      ),
    ));
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    final leave = find.byType(FilledButton);
    await tester.ensureVisible(leave);
    await tester.pumpAndSettle();
    await tester.tap(leave);
    await tester.pumpAndSettle();
    expect(find.text('open'), findsOneWidget);
  });
}
