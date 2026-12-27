import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/host.dart' as host;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('dev.ymemo/native');

  late Object answer;
  final calls = <String>[];
  setUp(() {
    calls.clear();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
      calls.add(call.method);
      return call.method == 'createFile' ? answer : null;
    });
  });

  Future<bool?> create(Future<void> Function(int) write) =>
      host.createFile(name: 'a.zip', mime: 'application/zip', write: write);

  test('the picked file is written', () async {
    answer = 7;
    int? wrote;
    expect(await create((fd) async => wrote = fd), true);
    expect(wrote, 7);
    expect(calls, ['createFile']);
  });

  test('a file that could not be finished is taken away again', () async {
    answer = 7;
    await expectLater(create((_) async => throw StateError('full')), throwsStateError);
    expect(calls, ['createFile', 'discardFile']);
  });

  test('backing out writes nothing and is no failure', () async {
    answer = 'cancelled';
    expect(await create((_) async => fail('nothing was picked')), null);
    answer = 'failed';
    expect(await create((_) async => fail('nothing was opened')), false);
  });
}
