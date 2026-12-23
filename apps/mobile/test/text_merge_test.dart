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

  test('the caret stays with its words', () {
    expect(movedCaret(2, from: 'one\ntwo', to: 'one\n\n\ntwo'), 2);
    expect(movedCaret(7, from: 'one\ntwo', to: 'one\n\n\ntwo'), 9);
    expect(movedCaret(5, from: 'one\n\n\ntwo', to: 'one\ntwo'), 4);
  });
}
