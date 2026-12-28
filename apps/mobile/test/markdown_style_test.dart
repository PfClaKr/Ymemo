// The markdown the body field draws as it is typed.
//
// These runs back an *editable* field: they have to put the memo back together character for
// character, or the caret ends up standing somewhere other than where the letter is. That is
// the property worth a test — the styling itself is visible the moment anyone types.
//
// Run with `flutter test` from `apps/mobile`.

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/code_highlight.dart';
import 'package:ymemo_mobile/markdown_style.dart';

const _base = TextStyle(fontSize: 14);

List<TextSpan> spans(String text) => markdownSpans(
      text,
      base: _base,
      marker: const Color(0xFF888888),
      codeBackground: const Color(0x11000000),
    );

String rebuilt(String text) => spans(text).map((s) => s.text!).join();

/// The style of the run holding the first occurrence of `needle`.
TextStyle styleOf(String text, String needle) =>
    spans(text).firstWhere((s) => s.text == needle).style!;

void main() {
  group('every character survives', () {
    for (final sample in <String>[
      '',
      'plain',
      '**bold**',
      'a **bold** b *italic* c `code` d ~~gone~~ e',
      '# heading\nbody',
      '```\nfn main() {}\n```\nafter',
      'unclosed **bold',
      '****',
      '`',
      '*a* *b* *c*',
      '```\n[a](b) [unclosed](x [x]\n```',
      '가족 **회의** 메모\n- 준비물\n- 안건',
      '\n\n\n',
      'trailing newline\n',
    ]) {
      test(sample.isEmpty ? '(empty)' : sample.replaceAll('\n', r'\n'), () {
        expect(rebuilt(sample), sample);
      });
    }
  });

  /// Writing outside a region is writing: the marks are characters, not instructions.
  test('ordinary lines are left exactly as typed', () {
    expect(styleOf('a **b** c', 'a **b** c').fontWeight, isNull);
    expect(styleOf('# Title', '# Title').fontSize, 14);
    expect(styleOf('a `b` c', 'a `b` c').fontFamily, isNull);
  });

  group('inside a bare fence the marks mean something', () {
    /// `text` wrapped in a bare fence, which is where markdown is read.
    String md(String body) => '```\n$body\n```';

    test('bold, italic, strike and code each get their own style', () {
      expect(styleOf(md('a **b** c'), 'b').fontWeight, FontWeight.w700);
      expect(styleOf(md('a *b* c'), 'b').fontStyle, FontStyle.italic);
      expect(styleOf(md('a _b_ c'), 'b').fontStyle, FontStyle.italic);
      expect(styleOf(md('a ~~b~~ c'), 'b').decoration, TextDecoration.lineThrough);
      expect(styleOf(md('a `b` c'), 'b').fontFamily, 'monospace');
    });

    test('the markers stay in the text, drawn faded', () {
      expect(rebuilt(md('**b**')), md('**b**'));
      expect(styleOf(md('**b**'), '**').color, const Color(0xFF888888));
    });

    test('an underscore inside a word is part of it, and two around one are bold', () {
      const names = 'file_name and other_name_2';
      expect(styleOf(md(names), names).fontStyle, isNull);
      expect(styleOf(md('밑_줄_은'), '밑_줄_은').fontStyle, isNull);
      expect(styleOf(md('a __b_c__ d'), 'b_c').fontWeight, FontWeight.w700);
      expect(styleOf(md('(_b_)'), 'b').fontStyle, FontStyle.italic);
      expect(rebuilt(md('__a__ _b_ c_d')), md('__a__ _b_ c_d'));
    });

    test('a heading is bigger, and only with a space after the hashes', () {
      expect(styleOf(md('# Title'), 'Title').fontSize, greaterThan(14));
      expect(styleOf(md('## Title'), 'Title').fontSize, greaterThan(14));
      // Seven is too many to be a heading, and `#tag` is a word.
      expect(styleOf(md('####### too deep'), '####### too deep').fontSize, 14);
      expect(styleOf(md('#tag here'), '#tag').fontSize, 14);
    });

    test("a link's text is underlined and its address fades, an underscore in it no italic", () {
      const link = 'see [the docs](https://example.com/a_b_c) here';
      expect(rebuilt(md(link)), md(link));
      expect(styleOf(md(link), 'the docs').decoration, TextDecoration.underline);
      expect(styleOf(md(link), '](https://example.com/a_b_c)').color, const Color(0xFF888888));
      expect(spans(md(link)).where((s) => s.style?.fontStyle == FontStyle.italic), isEmpty);
      // Outside a region the brackets are writing like any other, and the address a link.
      expect(styleOf(link, 'see [the docs](').decoration, isNull);
      expect(styleOf(link, 'https://example.com/a_b_c').decoration, TextDecoration.underline);
    });

    test('emphasis does not reach across a line or wrap nothing', () {
      expect(rebuilt(md('** **')), md('** **'));
      expect(styleOf(md('*a\nb*'), '*a').fontStyle, isNull);
    });
  });

  group('a memo that is markdown as a whole', () {
    List<TextSpan> whole(String text) => markdownSpans(text,
        base: const TextStyle(fontSize: 14, color: Color(0xFF000000)),
        marker: const Color(0xFF888888),
        codeBackground: const Color(0xFFEEEEEE),
        markdown: true);

    test('reads its marks anywhere, and every fence as code', () {
      final bold = whole('**a**').singleWhere((s) => s.text == 'a');
      expect(bold.style?.fontWeight, FontWeight.w700);
      expect(whole('```\n**a**\n```').any((s) => s.text == '**a**'), isTrue);
      const all = '> > # q\n---\n[[a]] #b\n> c\n\n| a |';
      expect(whole(all).map((s) => s.text).join(), all);
    });

    test('its quotes and rules are marked, and those of plain writing are not', () {
      const text = 'a\n> b\n> c\n---\n> ***\nd';
      expect([for (final m in marksIn(text, markdown: true)) (m.kind, m.range.textInside(text))], [
        (MarkKind.rule, '---'),
        (MarkKind.rule, '> ***'),
        (MarkKind.quote, '> ***'),
      ].toList()
        ..insert(0, (MarkKind.quote, '> b\n> c')));
      expect(marksIn(text), isEmpty);
    });

    test('a table is its header, what divides it, and the lines under it', () {
      const text = 'x\n| a | b\\|c |\n|:-:|--:|\n1 | 2\n| 3 |\n\n| no |\ny';
      final table = tablesIn(text, markdown: true).single;
      expect(table.rows, [
        ['a', 'b|c'],
        ['1', '2'],
        ['3'],
      ]);
      expect(table.columns, [TextAlign.center, TextAlign.right]);
      expect(text.substring(table.start, table.end), startsWith('| a'));
      expect(text.substring(table.start, table.end), endsWith('| 3 |'));
      expect(text.substring(table.rowStarts[1]), startsWith('1 | 2'));
      expect(tablesIn(text), isEmpty);
      expect(tablesIn('| a |\n|---|---|', markdown: true), isEmpty);
      expect(tablesIn('```\n| a |\n|---|\n```', markdown: true), isEmpty);
    });
  });

  test('a named fence is code, and a bare one is not', () {
    const code = '```c\nint x;\n```\nprose';
    expect(styleOf(code, 'int').fontFamily, 'monospace');
    expect(styleOf(code, 'prose').fontFamily, isNull);
    // A bare fence holds markdown, so its lines are not monospace.
    expect(styleOf('```\njust words\n```', 'just words').fontFamily, isNull);
  });

  test('code on a line of its own is not a fence', () {
    expect(codeBlockRanges('run\n```npm install```\nthen this'), isEmpty);
    expect(fenceTag('  ```rust '), 'rust');
    expect(fenceTag('````'), '');
    expect(fenceTag('``x'), isNull);
  });

  test('an unclosed named fence takes the rest of the memo', () {
    // Nothing in these lines is a C keyword, so each stays one run and can be looked up.
    const text = 'prose\n```c\nstill code\nand more of it';
    expect(styleOf(text, 'still code').fontFamily, 'monospace');
    expect(styleOf(text, 'and more of it').fontFamily, 'monospace');
  });

  /// The shape the whole thing is meant to make: writing, a markdown region, code in two
  /// languages, writing again.
  test('regions follow one another', () {
    const text = '```\n**md**\n```\nplain\n```c\nint x;\n```\n```html\n<b>hi</b>\n```\ntail';
    expect(rebuilt(text), text);
    expect(styleOf(text, 'md').fontWeight, FontWeight.w700);
    expect(styleOf(text, 'plain').fontFamily, isNull);
    expect(styleOf(text, 'int').fontFamily, 'monospace');
    expect(styleOf(text, 'tail').fontFamily, isNull);
  });

  group('a fence that names a language is coloured', () {
    /// The runs of one line, as (text, kind).
    List<(String, CodeKind)> runs(String line, String lang) {
      final scanner = CodeScanner(lang);
      var at = 0;
      return [
        for (final run in scanner.scan(line))
          (line.substring(at, at += run.length), run.kind),
      ];
    }

    test('every character survives, whatever the language', () {
      for (final (line, lang) in <(String, String)>[
        ('fn main() { let x = 1; }', 'rust'),
        ('// just a comment', 'rust'),
        (r'let s = "a " b"; // after', 'rust'),
        ('/* open', 'rust'),
        ("x = 'unterminated", 'python'),
        ('가나다 = "한글"  # 주석', 'python'),
        ("SELECT * FROM t WHERE a = 'b'", 'sql'),
        ('', 'rust'),
        ('utf8 and 3.14 and x2', 'rust'),
      ]) {
        expect(runs(line, lang).map((r) => r.$1).join(), line, reason: line);
      }
    });

    test('keywords, strings, numbers and comments are told apart', () {
      final got = runs('let x = 42; // note', 'rust');
      expect(got, contains(('let', CodeKind.keyword)));
      expect(got, contains(('42', CodeKind.number)));
      expect(got, contains(('// note', CodeKind.comment)));
      expect(runs('s = "hi"', 'python'), contains(('"hi"', CodeKind.string)));
    });

    test('an address does not start a comment', () {
      List<String> comments(String line, String lang) => [
            for (final (text, kind) in runs(line, lang))
              if (kind == CodeKind.comment) text
          ];
      expect(comments('url: http://a.b/#top', 'yaml'), isEmpty);
      expect(comments(r'echo ${#list[@]} $#', 'sh'), isEmpty);
      expect(comments('a { background: url(http://a.b/c.png); }', 'css'), isEmpty);
      expect(comments('ls # all', 'sh'), ['# all']);
      expect(comments('x = 1# one', 'python'), ['# one']);
      expect(comments(r'$a: 1; // one', 'scss'), ['// one']);
    });

    test('only whole words count', () {
      expect(runs('letter = 1', 'rust'), isNot(contains(('let', CodeKind.keyword))));
      expect(runs('utf8 = 1', 'rust'), isNot(contains(('8', CodeKind.number))));
    });

    test('Korean ends a number, and a space pasted from a web page is no letter', () {
      expect(runs('12개', 'python'), [('12', CodeKind.number), ('개', CodeKind.plain)]);
      expect(runs('\u00a0let x', 'rust'), contains(('let', CodeKind.keyword)));
      expect(runs('→12', 'rust'), contains(('12', CodeKind.number)));
      expect(runs('가let', 'rust'), isNot(contains(('let', CodeKind.keyword))));
    });

    test('a block comment runs past the end of a line', () {
      final scanner = CodeScanner('rust');
      scanner.scan('code /* start');
      // The second line is still inside the comment it opened.
      final second = scanner.scan('still comment */ code');
      expect(second.first.kind, CodeKind.comment);
    });

    test('a long string runs past the end of a line', () {
      List<String> strings(String code, String lang) {
        final scanner = CodeScanner(lang);
        final out = <String>[];
        for (final line in code.split('\n')) {
          var at = 0;
          for (final run in scanner.scan(line)) {
            final text = line.substring(at, at += run.length);
            if (run.kind == CodeKind.string) out.add(text);
          }
          expect(at, line.length);
        }
        return out;
      }

      expect(strings('x = """for\nif it\'s""" + \'a\'', 'python'), ['"""for', 'if it\'s"""', "'a'"]);
      expect(strings('f(`a \\` b\nreturn`)', 'js'), [r'`a \` b', 'return`']);
      expect(strings("a = ''\nif b", 'python'), ["''"]);
      expect(strings('`한글\n끝`; `x`', 'go'), ['`한글', '끝`', '`x`']);
      // A backslash escapes nothing in these, so it does not keep the string open.
      expect(strings('a := `C:\\`\nreturn a', 'go'), [r'`C:\`']);
      expect(strings('val a = """\\"""\nval b', 'kt'), [r'"""\"""']);
    });

    test('each language has its own words', () {
      for (final (line, lang, words) in <(String, String, List<String>)>[
        ('func main() { var x int }', 'go', ['func', 'var', 'int']),
        ('fun main() { val x = when (y) {} }', 'kt', ['fun', 'val', 'when']),
        ('guard let x = y else { return nil }', 'swift', ['guard', 'let', 'else', 'return', 'nil']),
        ('public interface A { boolean b(); }', 'java', ['public', 'interface', 'boolean']),
      ]) {
        final got = [
          for (final (text, kind) in runs(line, lang))
            if (kind == CodeKind.keyword) text
        ];
        expect(got, words, reason: lang);
      }
    });

    test('one very long line is coloured at once', () {
      final line = '{"key": 12, "b": [true, null]}, ' * 6400; // 200 KB, as pasted JSON is
      final took = Stopwatch()..start();
      expect(runs(line, 'json').length, greaterThan(6400));
      expect(took.elapsedMilliseconds, lessThan(2000));
    });

    test('markup colours its tags and attributes', () {
      final got = runs('<b class="x">hi</b>', 'html');
      expect(got, contains(('<b', CodeKind.keyword)));
      expect(got, contains(('</b', CodeKind.keyword)));
      expect(got, contains(('"x"', CodeKind.string)));
      expect(got.map((r) => r.$1).join(), '<b class="x">hi</b>');
    });

    test('an unknown language, or none, is left plain', () {
      expect(knownLanguage(''), isFalse);
      expect(knownLanguage('brainfuck'), isFalse);
      expect(CodeScanner('').colours, isFalse);
      expect(knownLanguage('rust') && knownLanguage('Python'), isTrue);
    });

    test('the whole memo still comes back with a coloured fence in it', () {
      const text = '```rust\nlet x = 1; // hi\n```\nafter';
      expect(rebuilt(text), text);
    });
  });

  group('a code block is painted whole, not line by line', () {
    test('only a fence that names a language makes a block, fences included', () {
      const text = 'a\n```rust\nfn x() {}\n```\n```\n**md**\n```\nb';
      final ranges = codeBlockRanges(text);
      expect(ranges, hasLength(1));
      expect(ranges.single.textInside(text), '```rust\nfn x() {}\n```');
    });

    test('an unclosed block runs to the end', () {
      const text = 'a\n```py\nx = 1';
      expect(codeBlockRanges(text).single.textInside(text), '```py\nx = 1');
    });

    test('without the block background the lines carry none, and inline code keeps its own', () {
      const text = '```rust\nfn x() {}\n```\n```\n`tick`\n```';
      final runs = markdownSpans(
        text,
        base: _base,
        marker: const Color(0xFF888888),
        codeBackground: const Color(0x11000000),
        blockBackground: false,
      );
      expect(runs.map((s) => s.text!).join(), text);
      expect(runs.firstWhere((s) => s.text == 'fn').style!.backgroundColor, isNull);
      expect(runs.firstWhere((s) => s.text == 'tick').style!.backgroundColor,
          const Color(0x11000000));
    });
  });

  group('a photo in the writing is placed where the field puts the words', () {
    // Where the field itself starts the line after [prefix], against what `heightAsDrawn`
    // says — at a system text size above default, after a heading and a wrapped code line.
    Future<void> check(WidgetTester tester, String prefix, String rest, double scale) async {
      const base = TextStyle(fontSize: 16, height: 1.5);
      const width = 220.0;
      final text = '$prefix\n$rest';
      await tester.pumpWidget(MaterialApp(
        home: MediaQuery(
          data: MediaQueryData(textScaler: TextScaler.linear(scale)),
          child: Material(
            child: Align(
              alignment: Alignment.topLeft,
              child: SizedBox(
                width: width,
                child: TextField(
                  controller: MarkdownEditingController(
                    text: text,
                    marker: const Color(0xFF888888),
                    codeBackground: const Color(0x11000000),
                    blockBackground: false,
                  ),
                  style: base,
                  maxLines: null,
                  decoration: const InputDecoration(
                    contentPadding: EdgeInsets.zero,
                    border: InputBorder.none,
                    filled: false,
                  ),
                ),
              ),
            ),
          ),
        ),
      ));
      final editable = tester.allRenderObjects.whereType<RenderEditable>().first;
      final next = prefix.length + 1;
      // The caret's top is the line's; a glyph's box is drawn inside it by font metrics the
      // two layouts measure differently, the line pitch they share.
      final onScreen = editable.getLocalRectForCaret(TextPosition(offset: next)).top;
      final measured = heightAsDrawn(
        prefix,
        width: width,
        base: base,
        marker: const Color(0xFF888888),
        codeBackground: const Color(0x11000000),
        textScaler: TextScaler.linear(scale),
      );
      expect(measured, closeTo(onScreen, 0.5));
    }

    testWidgets('plain lines, at a larger system text size', (tester) async {
      await check(tester, 'one\ntwo\nthree', 'after', 1.4);
    });

    testWidgets('after a heading and a code line long enough to wrap', (tester) async {
      await check(
        tester,
        '```\n# A heading\n```\n```rust\nlet s = "a string long enough to wrap";\n```',
        'after',
        1.3,
      );
    });
  });

  /// A phone keyboard composes the word being typed, and the styling stood down for it.
  testWidgets('the styling stands while the keyboard is composing', (tester) async {
    late BuildContext context;
    await tester.pumpWidget(Builder(builder: (c) {
      context = c;
      return const SizedBox();
    }));
    final body = MarkdownEditingController(
      marker: const Color(0xFF888888),
      codeBackground: const Color(0x11000000),
    );
    addTearDown(body.dispose);
    const text = '```\n# 회의\n**굵게** ~~지움~~';
    for (final word in ['회의', '게** ~~지']) {
      final at = text.indexOf(word);
      body.value = TextEditingValue(
        text: text,
        selection: TextSelection.collapsed(offset: at + word.length),
        composing: TextRange(start: at, end: at + word.length),
      );
      final drawn = body
          .buildTextSpan(context: context, style: _base, withComposing: true)
          .children!
          .cast<TextSpan>();
      expect(drawn.map((s) => s.text).join(), text);
      final under = drawn.where(
          (s) => s.style!.decoration?.contains(TextDecoration.underline) ?? false);
      expect(under.map((s) => s.text).join(), word);
      final title = drawn.firstWhere((s) => s.text == '회의').style!;
      expect(title.fontWeight, FontWeight.w700);
      final gone = drawn.lastWhere((s) => s.text!.contains('지')).style!;
      expect(gone.decoration!.contains(TextDecoration.lineThrough), isTrue);
    }
  });
}
