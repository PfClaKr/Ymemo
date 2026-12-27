import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/screens/sync_screen.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/sync.dart';

class _Strings implements FfiStrings {
  @override
  dynamic noSuchMethod(Invocation i) => 'x';
}

class _Sync extends SyncController {
  _Sync() : super(const SyncPaths(homeDir: '/nowhere', vaultDir: '/nowhere/vault'));

  bool up = false;
  bool daemon = true;
  bool busy = false;
  String? lan;

  @override
  bool get running => daemon;

  @override
  String? get pairingCode => 'YMEMO1:ME';

  @override
  Future<List<FfiSharedDevice>> devices() async =>
      daemon ? [FfiSharedDevice(id: 'PEER-1', name: 'desk', connected: up)] : const [];

  @override
  Future<String?> lanStart() async =>
      busy ? throw Exception('port in use') : lan = '123456';
  @override
  Future<String?> lanCode() async => lan;
  @override
  Future<List<String>> lanPollPaired() async => const [];
  @override
  Future<void> lanStop() async {}
  @override
  Future<String> pairWith(String code) async => 'PEER-1';
  @override
  Future<String> verificationCode(String peerDeviceId) async => 'ABCD-1234';
  @override
  Future<void> unpair(String deviceId) async {}
}

void main() {
  testWidgets('a code typed with the space it is shown with keeps its last digit',
      (tester) async {
    tester.view.physicalSize = const Size(1200, 4000);
    addTearDown(tester.view.reset);
    await tester.pumpWidget(MaterialApp(home: SyncScreen(strings: _Strings(), sync: _Sync())));
    await tester.pump();
    final code = find.byType(TextField).first;
    await tester.enterText(code, '482 913');
    expect(tester.widget<TextField>(code).controller!.text, '482913');
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('a device that connects while the screen is open is shown connected',
      (tester) async {
    tester.view.physicalSize = const Size(1200, 4000);
    addTearDown(tester.view.reset);
    final sync = _Sync();
    await tester.pumpWidget(MaterialApp(home: SyncScreen(strings: _Strings(), sync: sync)));
    await tester.pump();
    expect(find.text('desk'), findsOneWidget);
    expect(find.byIcon(Icons.link_off), findsOneWidget);

    sync.up = true;
    await tester.pump(const Duration(seconds: 2));
    await tester.pump();
    expect(find.byIcon(Icons.link_off), findsNothing);

    // The daemon restarting does not empty the list.
    sync.daemon = false;
    await tester.pump(const Duration(seconds: 2));
    await tester.pump();
    expect(find.text('desk'), findsOneWidget);

    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('removing the device it waits for ends the wait', (tester) async {
    tester.view.physicalSize = const Size(1200, 4000);
    addTearDown(tester.view.reset);
    await tester.pumpWidget(MaterialApp(home: SyncScreen(strings: _Strings(), sync: _Sync())));
    await tester.pump();
    await tester.enterText(find.byType(TextField).last, 'YMEMO1:PEER');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pump();
    await tester.pump();
    expect(find.text('ABCD-1234'), findsOneWidget);

    await tester.tap(find.byIcon(Icons.delete_outline));
    await tester.pump(const Duration(milliseconds: 300));
    await tester.tap(find.byType(FilledButton).last);
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pump();
    expect(find.text('ABCD-1234'), findsNothing);

    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('an error that kept the code away goes once the code is there', (tester) async {
    tester.view.physicalSize = const Size(1200, 4000);
    addTearDown(tester.view.reset);
    final sync = _Sync()..busy = true;
    await tester.pumpWidget(MaterialApp(home: SyncScreen(strings: _Strings(), sync: sync)));
    await tester.pump();
    expect(find.textContaining('port in use'), findsOneWidget);

    sync.busy = false;
    await tester.pump(const Duration(seconds: 1));
    await tester.pump();
    expect(find.textContaining('port in use'), findsNothing);
    expect(find.textContaining('123'), findsWidgets);

    await tester.pumpWidget(const SizedBox());
  });
}
