// How a memo is named when it has no title of its own.
//
// Run with `flutter test` from `apps/mobile`.

import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/memo_title.dart';
import 'package:ymemo_mobile/src/rust/api.dart';

/// A memo, with no title of its own unless one is given.
FfiMemo _memo(String body, {String title = ''}) => FfiMemo(
      id: 'id',
      title: title,
      body: body,
      color: 'yellow',
      opacity: 100,
      groupId: '',
      createdAt: 0,
      updatedAt: 0,
      hasPhoto: false, hasFile: false, markdown: false,
    );

void main() {
  test('the name is the first line of the writing', () {
    expect(firstLine('shopping\nmilk'), 'shopping');
    expect(firstLine('\n\n  spaced  \n'), 'spaced');
    expect(firstLine(''), '');
  });

  test('a title of nothing but spaces is no title', () {
    expect(rowTitle(_memo('shopping\nmilk', title: ' '), ''), 'shopping');
    expect(rowPreview(_memo('shopping\nmilk', title: ' ')), 'milk');
  });

  test('an indented hash is not a heading, here or in the note', () {
    expect(firstLine('```\n  # note\n```'), '# note');
    expect(firstLine('```\n#  note\n```'), 'note');
  });

  test('a fence is not a name', () {
    // A memo that opens with a code block is about what is inside it.
    expect(firstLine('```rust\nfn main() {}\n```'), 'fn main() {}');
    expect(firstLine('```\n**bold**\n```'), '**bold**');
  });

  // The same cases as `a_headings_hashes_are_not_part_of_the_name` in the desktop's
  // sticky.rs; the two derive the same name or a memo reads as two on two devices.
  test("a heading's hashes are not part of the name", () {
    expect(firstLine('```\n# 회의록\n본문\n```'), '회의록');
    expect(firstLine('```\n### Deep\n```'), 'Deep');
    // Outside a markdown region a hash is a character, which is how it is drawn.
    expect(firstLine('# tag\nbody'), '# tag');
    // Inside a fence that named a language it is code, and code is shown as written.
    expect(firstLine('```py\n# comment\n```'), '# comment');
    expect(firstLine('```c\n```\n# still plain'), '# still plain');
    // Not a heading: no space, and too many hashes.
    expect(firstLine('```\n#tag\n```'), '#tag');
    expect(firstLine('```\n####### deep\n```'), '####### deep');
    // A heading with no words names nothing, so the line below is asked instead.
    expect(firstLine('```\n# \n본문\n```'), '본문');
    expect(firstLine('```\n# \n```'), '');
    expect(firstLine('```\n#\n```'), '#');
  });

  test('the preview drops the whole line the name came from', () {
    // Including the hashes, which the name itself does not carry — and the fences, which
    // are markup: the row draws one line, and it used to be a lone ```.
    expect(rowPreview(_memo('```\n# 회의록\n본문\n```')), '본문');
  });

  test('the preview is what follows the title, on one line, as the desktop has it', () {
    expect(rowPreview(_memo('장보기\n- 우유\n\n```\n- 계란\n```')), '우유 계란');
    const titled = FfiMemo(
      id: 'id',
      title: '회의',
      body: '결정 사항\n배포는 금요일',
      color: 'yellow',
      opacity: 100,
      groupId: '',
      createdAt: 0,
      updatedAt: 0,
      hasPhoto: false, hasFile: false, markdown: false,
    );
    expect(rowPreview(titled), '결정 사항 배포는 금요일');
    // Beginning with the title's word does not make a line the title; being cut to it does.
    expect(rowPreview(_memo('회의실 예약하기\n2층', title: '회의')), '회의실 예약하기 2층');
    expect(rowPreview(_memo('${'가' * 60}\n다음', title: '가' * 40)), '다음');
    expect(rowPreview(_memo('코드\n```rust\nfn main() {}\n```')), 'fn main() {}');
  });

  test('single emphasis marks leave the preview but arithmetic stays', () {
    // Same cases as the desktop's `single_emphasis_marks_leave_the_preview_but_arithmetic_stays`.
    String preview(String line) => rowPreview(_memo('제목\n$line'));
    expect(preview('**bold** and *italic*'), 'bold and italic');
    expect(preview('_기울임_ 그리고 *강조*'), '기울임 그리고 강조');
    expect(preview('3*4*5 = 60'), '3*4*5 = 60');
    expect(preview('snake_case_name'), 'snake_case_name');
    expect(preview('a * b * c'), 'a * b * c');
    expect(preview('*unclosed'), '*unclosed');
    expect(preview('**굵게**는 __밑줄__'), '굵게는 밑줄');
    expect(preview('2**10 = 1024'), '2**10 = 1024');
    expect(preview('a__b__c'), 'a__b__c');
    expect(preview('~~취소~~ [링크](https://a.b/c) 끝'), '취소 링크 끝');
    expect(preview('a[0](x y) [](b) f[1]('), 'a[0](x y) [](b) f[1](');
  });

  test('code is previewed as it is written', () {
    expect(
      rowPreview(_memo('```python\nclass A:\n    def __init__(self):\n    # `x`\n```\n**끝**')),
      'def __init__(self): # `x` 끝',
    );
  });

  test('a title taken from the writing is the whole line, for the row to cut', () {
    final long = '가' * 60;
    expect(rowTitle(_memo('$long\n다음'), ''), long);
    expect(rowTitle(_memo('$long\n다음', title: '가' * 40), ''), long);
    expect(rowTitle(_memo(long, title: '회의'), ''), '회의');
  });

  test('a long line is capped where the desktop caps it', () {
    expect(firstLine('a' * 60).length, 40);
  });

  test('a memo that is markdown is named and previewed as such', () {
    const memo = FfiMemo(
        id: 'a', title: '', body: '# 회의록\n| a | b |\n|---|---|\n```\n# x\n```', color: 'yellow',
        opacity: 100, groupId: '', hasPhoto: false, hasFile: false, markdown: true,
        createdAt: 0, updatedAt: 0);
    expect(rowTitle(memo, ''), '회의록');
    expect(rowPreview(memo), '| a | b | # x');
  });
}
