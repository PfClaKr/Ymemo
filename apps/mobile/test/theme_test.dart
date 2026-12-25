import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/theme.dart';

void main() {
  /// The main buttons came out in the system's font beside everything else in the app's.
  testWidgets('every button is written in the font of the app', (tester) async {
    await tester.pumpWidget(MaterialApp(
      theme: ymemoTheme(Brightness.light),
      home: Column(children: [
        FilledButton(onPressed: () {}, child: const Text('filled')),
        OutlinedButton(onPressed: () {}, child: const Text('outlined')),
        TextButton(onPressed: () {}, child: const Text('text')),
      ]),
    ));
    for (final label in ['filled', 'outlined', 'text']) {
      final style = tester.renderObject<RenderParagraph>(find.text(label)).text.style!;
      expect((style.fontFamily, style.fontSize), ('Pretendard', 14), reason: label);
    }
  });
}
