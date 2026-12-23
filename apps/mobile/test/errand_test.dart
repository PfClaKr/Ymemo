import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/errand.dart';

void main() {
  test('an errand runs until its trip comes back, also when the trip fails', () async {
    expect(Errand.running, isFalse);
    final answer = await Errand.run(() async {
      expect(Errand.running, isTrue);
      return 1;
    });
    expect(answer, 1);
    expect(Errand.running, isFalse);

    await expectLater(Errand.run(() async => throw StateError('no camera')), throwsStateError);
    expect(Errand.running, isFalse);
  });
}
