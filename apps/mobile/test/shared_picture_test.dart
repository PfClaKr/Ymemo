import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/ui_util.dart';

void main() {
  final messenger = TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger;
  const channel = MethodChannel('dev.ymemo/native');
  final heic = Uint8List.fromList([0, 0, 0, 24, ...'ftypheic'.codeUnits, 0, 0, 0, 0]);
  final jpeg = Uint8List.fromList([0xff, 0xd8, 0xff, 0xe0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);

  test('a phone photo in HEIC goes in as a JPEG', () async {
    messenger.setMockMethodCallHandler(channel, (call) async => jpeg);
    final photo = await sharedPicture(heic, 'IMG.1.heic', 'image/heic');
    expect([photo.bytes, photo.name, photo.mime], [jpeg, 'IMG.1.jpg', 'image/jpeg']);
  });

  test('one that cannot be decoded, or needs no change, is kept as it is', () async {
    messenger.setMockMethodCallHandler(channel, (call) async => null);
    expect((await sharedPicture(heic, 'a.heic', '')).bytes, heic);
    messenger.setMockMethodCallHandler(channel, (call) async => heic);
    final photo = await sharedPicture(jpeg, 'a.jpg', '');
    expect([photo.bytes, photo.name, photo.mime], [jpeg, 'a.jpg', '']);
  });
}
