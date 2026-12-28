import 'dart:math';

import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/text_merge.dart';

void main() {
  // A photo's room is opened in the stored text while the user goes on typing in the field.
  test('typing while a photo\'s room opens keeps both', () {
    expect(mergeEdits(base: 'one\ntwo', theirs: 'one\n\n\ntwo', mine: 'one\ntwo!'), 'one\n\n\ntwo!');
    expect(mergeEdits(base: 'one\ntwo', theirs: 'one\ntwo\n\n', mine: 'One\ntwo'), 'One\ntwo\n\n');
  });

  test('one side alone is taken as it is', () {
    expect(mergeEdits(base: 'a', theirs: 'b', mine: 'a'), 'b');
    expect(mergeEdits(base: 'a', theirs: 'a', mine: 'b'), 'b');
    expect(mergeEdits(base: 'a', theirs: 'b', mine: 'b'), 'b');
  });

  test('what was typed wins where the two overlap', () {
    expect(mergeEdits(base: 'abc', theirs: 'aXc', mine: 'aYYc'), 'aYYc');
  });

  // A device that was away comes back with its changes above and below what is being typed.
  test('several edits from another device are all kept', () {
    expect(
        mergeEdits(base: 'a\nb\nc\nd\n', theirs: 'A\nb\nc\nx\nd!\n', mine: 'a\nb\nc typed\nd\n'),
        'A\nb\nc typed\nx\nd!\n');
    expect(mergeEdits(base: 'a\nb\nc\n', theirs: 'A\nB\nC\n', mine: 'a\nb2\nc\n'), 'A\nB2\nC\n');
    expect(mergeEdits(base: 'a\nb\nc\n', theirs: 'A\nB\nC\n', mine: 'a\nx\nc\n'), 'A\nx\nC\n');
    expect(movedCaret(3, from: 'a\nb\nc\n', to: 'new\na\nb\nc!\n'), 7);
  });

  test('whatever they changed, typing at either end keeps all of it', () {
    final random = Random(7);
    String text() => [
          for (var i = random.nextInt(9); i > 0; i--) ['a', 'b', '가', '😀', ''][random.nextInt(5)]
        ].join('\n');
    for (var i = 0; i < 5000; i++) {
      final base = '${text()}|', theirs = '${text()}|';
      expect(mergeEdits(base: base, theirs: theirs, mine: '$base!'), '$theirs!');
      expect(mergeEdits(base: '|$base', theirs: '|$theirs', mine: '!|$base'), '!|$theirs');
      expect(movedCaret(base.length, from: base, to: theirs), theirs.length);
    }
  });

  test('a line added under the last one leaves what is typed there on its own', () {
    for (final theirs in ['one\ntwo\nX', 'zero\none\ntwo\nX', 'one!\ntwo\nX\n']) {
      final merged = mergeEdits(base: 'one\ntwo', theirs: theirs, mine: 'one\ntwo a');
      expect(merged, theirs.replaceFirst('two', 'two a'));
      expect(movedCaret(9, from: 'one\ntwo a', to: merged), merged.indexOf('two a') + 5);
    }
  });

  test('the caret stays with its words', () {
    expect(movedCaret(2, from: 'one\ntwo', to: 'one\n\n\ntwo'), 2);
    expect(movedCaret(7, from: 'one\ntwo', to: 'one\n\n\ntwo'), 9);
    expect(movedCaret(5, from: 'one\n\n\ntwo', to: 'one\ntwo'), 4);
  });
}
