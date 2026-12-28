import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/memo_title.dart';
import 'package:ymemo_mobile/src/rust/api.dart';

FfiMemo _memo(String body) => FfiMemo(
    id: 'm', title: '', body: body, color: 'yellow', opacity: 100, groupId: '',
    hasPhoto: false, hasFile: false, markdown: false, createdAt: 0, updatedAt: 0);

void main() {
  test('a result quotes what follows its title', () {
    final hit = resultSnippet(_memo('분기 보고 초안\n숫자 확인 필요'), '확인')!;
    expect((hit.before, hit.match, hit.after), ('숫자 ', '확인', ' 필요'));
    // In the title alone, which the row shows as it is.
    expect(resultSnippet(_memo('항공권 확인\n6월'), '확인'), isNull);
  });

  test('the snippet is the match in its words', () {
    final hit = searchSnippet('회의록\n결정 사항\n배포는 금요일에 합니다. 담당은 윤', '금요일')!;
    expect(hit.match, '금요일');
    expect(hit.before.startsWith('…'), isTrue);
    expect(hit.after.startsWith('에 합니다'), isTrue);
  });

  test('it starts on a word, not halfway into one', () {
    final hit = searchSnippet('Decisions ship on Friday', 'friday')!;
    expect(hit.before, '…ship on ');
  });

  test('case does not matter, and no match is none', () {
    expect(searchSnippet('Hello World', 'world')!.match, 'World');
    expect(searchSnippet('nothing here', 'zzz'), isNull);
    expect(searchSnippet('anything', '  '), isNull);
  });

  test('two spaces typed, or a line break between the words, are still a match', () {
    expect(holds('bread\n  milk', searchNeedle('Bread  milk ')), isTrue);
    expect(holds('breadmilk', searchNeedle('bread milk')), isFalse);
    expect(searchSnippet('bread\n  milk', 'bread  milk')!.match, 'bread milk');
  });

  test('a letter that grows when lower-cased does not hide the match', () {
    final hit = searchSnippet('İzmir gezisi: Otel', 'otel')!;
    expect((hit.before, hit.match, hit.after), ('…gezisi: ', 'Otel', ''));
  });

  test('fences and indentation stay out of the snippet', () {
    final hit = searchSnippet('코드\n```rust\nfn main() {\n    println!("hi");\n}\n```', 'print')!;
    expect(hit.before, '…main() { ');
    expect(hit.after.contains('`'), isFalse);
  });
}
