import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/links.dart';
import 'package:ymemo_mobile/src/rust/api.dart';

FfiMemo _memo(String title, String body, {String id = '', int at = 0, bool markdown = false}) =>
    FfiMemo(
        id: id,
        title: title,
        body: body,
        color: 'yellow',
        opacity: 100,
        groupId: '',
        hasPhoto: false,
        hasFile: false,
        markdown: markdown,
        createdAt: 0,
        updatedAt: at);

List<(String, Target)> _found(String text, {bool markdown = false}) => [
      for (final l in links(text, markdown: markdown)) (text.substring(l.start, l.end), l.target)
    ];

List<String> _webs(String text) =>
    [for (final (s, t) in _found(text)) if (t is WebTarget) s];

/// The cases of `links.rs`, which has to read a memo the same way.
void main() {
  test('an address ends where the sentence goes on', () {
    expect(_webs('see https://a.com/b?c=1&d=2.'), ['https://a.com/b?c=1&d=2']);
    expect(_webs('(https://a.com/x_(y))'), ['https://a.com/x_(y)']);
    expect(_webs('https://a.com에서 봄'), ['https://a.com']);
    expect(_webs('https://ko.wikipedia.org/wiki/한글, 그리고'),
        ['https://ko.wikipedia.org/wiki/한글']);
    expect(_webs('https://한글.kr/a'), ['https://한글.kr/a']);
    expect(_webs('HTTP://A.com http://localhost:8080/x'),
        ['HTTP://A.com', 'http://localhost:8080/x']);
    expect(_webs('https:// xhttps://a.com www. www.a'), isEmpty);
    expect(_found('www.a.com').single.$2, const WebTarget('https://www.a.com'));
  });

  test('only the web is opened', () {
    for (final bad in ['file:///etc/passwd', 'javascript:alert(1)', 'intent://x', 'https://a b']) {
      expect(web(bad), isNull, reason: bad);
    }
    expect(_found('[a](file:///x)', markdown: true), isEmpty);
    expect(_found('[a](https://b.c/#d)', markdown: true),
        [('[a](https://b.c/#d)', const WebTarget('https://b.c/#d'))]);
  });

  test('a tag is a word after a hash', () {
    List<String> tagged(String s) => tags(s, markdown: false);
    expect(tagged('#회의 (#work/a), #a_b-'), ['회의', 'work/a', 'a_b']);
    expect(tagged('#Work #work'), ['Work']);
    expect(tagged('#1 a#b # x ## y #a#b https://a.com/#frag'), isEmpty);
    expect(tagged('```c\n#include\n```\n#yes'), ['yes']);
    expect(tagged('```\n#in\n`#no`\n```'), ['in']);
    expect(tags('```\n#include\n```\n#yes', markdown: true), ['yes']);
  });

  test('a memo is linked by its name', () {
    expect(_found('가 [[ 회의록 ]] 나'), [('[[ 회의록 ]]', const MemoTarget('회의록'))]);
    expect(_found('[[]] [[a] [[a\n]] [b]'), isEmpty);
    final memos = [
      _memo('', '# 회의록\n본문', at: 2, markdown: true),
      _memo('회의록', 'x', at: 1),
    ];
    expect(findMemo(memos, '회의록')!.updatedAt, 2);
    expect(findMemo(memos, '회의'), isNull);
    final bold = [_memo('프로젝트 **계획**', '')];
    expect(findMemo(bold, '프로젝트  계획'), isNotNull);
    expect(findMemo(bold, '**'), isNull);
    final long = '가' * 60;
    final cut = [_memo('가' * 40, long)];
    expect(findMemo(cut, long), isNotNull);
    expect(findMemo(cut, '가' * 40), isNotNull);
  });

  test('a link being typed is offered names', () {
    expect(beingLinked('a [[회의', 6), (start: 2, typed: '회의'));
    expect(beingLinked('[[a]] b', 7), isNull);
    expect(beingLinked('[[a]]', 3), isNull);
    expect(beingLinked('[[a\nb', 5), isNull);
    expect(beingLinked('[[ab c]] d', 3), isNull);
    expect(beingLinked('[[a b [[c]]', 3), (start: 0, typed: 'a'));
    final memos = [_memo('주간 회의', '', id: '1'), _memo('회의록', '', id: '2'), _memo('a]b', '', id: '3')];
    expect(suggest(memos, '회의', except: ''), ['회의록', '주간 회의']);
    expect(suggest(memos, '', except: '', most: 1), hasLength(1));
    expect(suggest(memos, '회의록', except: '2'), isEmpty);
  });

  test('a tag is searched whole, and by its beginning until then', () {
    final memos = [_memo('', '#회의 a'), _memo('', '#회의록 b'), _memo('', '회의 c')];
    expect(withTag(memos, '회의'), hasLength(1));
    expect(withTag(memos, '회'), hasLength(2));
    expect(tagQuery(' #회의 '), '회의');
    expect([tagQuery('#'), tagQuery('회의'), tagQuery('#a b')], [null, null, null]);
    expect(allTags(memos), ['회의', '회의록']);
  });
}
