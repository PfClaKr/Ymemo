import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/security.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation invocation) => switch (invocation.memberName) {
        #recoveryWarning => '지금 적어두세요. 이 화면을 벗어나면 다시 볼 수 없습니다.',
        #copy => 'copy',
        #copied => 'copied',
        #currentPassword => 'current',
        #newPassword => 'new',
        #confirmPassword => 'again',
        #passwordTooShort => 'too short',
        #passwordMismatch => 'not the same',
        #changePassword => 'change',
        _ => '확인',
      };
}

class _Core implements RustLibApi {
  @override
  Future<int> crateApiPasswordMinChars() async => 8;
  @override
  Future<bool> crateApiVaultHasRecoveryCode({required String vaultDir}) async => false;
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  final strings = _Strings();
  setUpAll(() => RustLib.initMock(api: _Core()));

  testWidgets('copying the recovery code leaves the way out in reach', (tester) async {
    tester.binding.defaultBinaryMessenger
        .setMockMethodCallHandler(SystemChannels.platform, (_) async => null);
    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () => showRecoveryCode(context, strings, 'AAAA-BBBB'),
          child: const Text('open'),
        ),
      ),
    ));
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('copy'));
    await tester.pumpAndSettle();
    expect(find.text('copied'), findsOneWidget);
    await tester.tap(find.byType(FilledButton));
    await tester.pumpAndSettle();
    expect(find.text('open'), findsOneWidget);
  });

  testWidgets('a new password says what is wrong with it as it is typed', (tester) async {
    await tester.pumpWidget(MaterialApp(home: SecurityScreen(strings: strings, vaultDir: '')));
    await tester.pump();
    bool offered() =>
        tester.widget<FilledButton>(find.byType(FilledButton)).onPressed != null;
    Future<void> type(int field, String text) async {
      await tester.enterText(find.byType(TextField).at(field), text);
      await tester.pump();
    }

    await type(0, 'the old one');
    await type(1, 'short');
    expect(find.text('too short'), findsOneWidget);
    await type(1, 'long enough');
    expect(find.text('too short'), findsNothing);
    await type(2, 'long enoug');
    expect(find.text('not the same'), findsOneWidget);
    expect(offered(), isFalse);
    await type(2, 'long enough');
    expect(find.text('not the same'), findsNothing);
    expect(offered(), isTrue);
  });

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
