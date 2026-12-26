/**
 * A deck as Markdown: how a card is written, and that a card's text never reads as markup,
 * which a reader of GitHub's Markdown (`marked`) is asked.
 */
import { marked } from 'marked';
import { describe, expect, it } from 'vitest';

import { deckMarkdown, textMarkdown, type ExportedCard } from '$lib/logic/fsrs-export.ts';

const words = { question: 'Question', answer: 'Answer', notes: 'Notes', quote: 'Quote' };
const card = (over: Partial<ExportedCard> = {}): ExportedCard => ({
  kind: 'Q/A',
  cloze: false,
  front: 'What is it?',
  back: 'This.',
  clozeIndex: 1,
  details: [],
  ...over,
});
const deck = (...cards: ExportedCard[]) =>
  deckMarkdown({ title: 'Flashcards', details: [['Cards', String(cards.length)]], cards, words });

describe('a deck as Markdown', () => {
  it('has a heading, what the deck is, and each card under its number', () => {
    expect(
      deck(
        card({ details: [['State', 'New']] }),
        card({
          kind: 'Cloze',
          cloze: true,
          front: 'In Rust, {{c1::`RefCell<T>`::a type}} checks {{c2::borrows}} at run time.',
          back: 'Single thread.\nSee the book.',
          quote: 'Interior\n\nmutability',
          details: [
            ['State', 'Review'],
            ['Tags', 'rust, own_ership'],
          ],
        }),
      ),
    ).toBe(`# Flashcards

- Cards: 2

---

## 1. Q/A

**Question**

What is it?

**Answer**

This.

- State: New

---

## 2. Cloze

**Question**

In Rust, \\[a type\\] checks borrows at run time.

**Answer**

\`RefCell<T>\`

**Notes**

Single thread.  
See the book.

**Quote**

> Interior
>
> mutability

- State: Review
- Tags: rust, own_ership
`);
  });

  it('hides a blank without a hint behind an ellipsis, and joins what one number hides', () => {
    const written = deck(
      card({
        cloze: true,
        front: '{{c2::a}} and {{c2::b}}, not {{c1::c}}',
        back: '',
        clozeIndex: 2,
      }),
    );
    expect(written).toContain('\\[…\\] and \\[…\\], not c\n');
    expect(written).toContain('**Answer**\n\na / b\n');
    expect(written).not.toContain('**Notes**');
  });
});

describe('the text of a card in Markdown', () => {
  it('has its marks escaped, at the start of a line too', () => {
    expect(textMarkdown('*a* _b_ snake_case [x](y) <img src=x> ~~z~~ a|b &amp; \\')).toBe(
      '\\*a\\* \\_b\\_ snake_case \\[x\\](y) \\<img src=x\\> \\~\\~z\\~\\~ a\\|b \\&amp; \\\\',
    );
    expect(textMarkdown('# h\n- l\n+ l\n1. o\n2) o\n---\n===\n> q\n3.14')).toBe(
      ['\\# h', '\\- l', '\\+ l', '1\\. o', '2\\) o', '\\---', '\\===', '\\> q', '3.14'].join(
        '  \n',
      ),
    );
  });

  it('keeps formulas and code as they are, on one line and never a tag', () => {
    expect(textMarkdown('If $a_1*b$ then `x_*y*` costs \\$5')).toBe(
      'If $a_1*b$ then `x_*y*` costs \\$5',
    );
    expect(textMarkdown('$$\na % note\n- b<c\n$$')).toBe('$$ a - b< c $$');
    expect(textMarkdown('``` open')).toBe('\\`\\`\\` open');
  });

  it('keeps its lines, its paragraphs and its indents', () => {
    expect(textMarkdown('\r\na\r\n    b\n\n\n\nc\u0007\n')).toBe(
      'a  \n\u{a0}\u{a0}\u{a0}\u{a0}b\n\nc',
    );
  });

  it('keeps an address whole, and nothing after it', () => {
    const html = marked.parse(
      textMarkdown('see <https://x.dev/~a/b_c_?d=1&e=2> or (http://y.dev/*z*, http://z.dev).'),
      { async: false },
    );
    expect(html).toContain('&lt;<a href="https://x.dev/~a/b_c_?d=1&amp;e=2">');
    expect(html).toContain('(<a href="http://y.dev/*z*">http://y.dev/*z*</a>, ');
    expect(html).toContain('<a href="http://z.dev">http://z.dev</a>).');
  });

  it.each([
    ['https://docs.example.org/files/page*.html', 'https://docs.example.org/files/page*.html'],
    ['http://[::1]:8080/a|b', 'http://[::1]:8080/a|b'],
    ['(https://x.dev/a_(b)_c)', 'https://x.dev/a_(b)_c'],
    ['[https://x.dev/a[1]].', 'https://x.dev/a[1]'],
    ['**https://x.dev/a**', 'https://x.dev/a'],
    ['"https://x.dev/it\'s"', "https://x.dev/it's"],
  ])('links the address in %s to where it leads', (text, address) => {
    const written = textMarkdown(text);
    const links: string[] = [];
    void marked.walkTokens(marked.lexer(written), (token) => {
      if (token.type === 'link') links.push(String(token.href));
    });
    expect(links).toEqual([address]);
    expect(written.replace(`<${address}>`, address).replaceAll('\\', '')).toBe(text);
  });

  it.each([
    'https://[bad',
    'http://a|b/c',
    'https://',
    'http://localhost:PORT/callback?next=https://x.dev/a*b',
    'http://[a:https://x.dev/a*b, http://c|d:https://y.dev/_z_.',
    'www.x.dev/a*b and http://a|b/www.x.dev/a*b',
    'www.[(www.x.dev/a*b',
  ])('leaves %s as text, without a link or a stray backslash', (text) => {
    const html = marked.parse(textMarkdown(text), { async: false });
    expect(html.trim()).toBe(`<p>${text}</p>`);
  });

  it('links the address after a word and a colon, and reads an entity at the end as text', () => {
    expect(textMarkdown('note:https://example.com')).toBe('note:<https://example.com>');
    expect(textMarkdown('ftp://x.dev/a*b')).toBe('<ftp://x.dev/a*b>');
    expect(textMarkdown('see www.x.dev/a, or note: b')).toBe('see www.x.dev/a, or note: b');
    const html = marked.parse(textMarkdown('http://[bad&amp;'), { async: false });
    expect(html).toContain('http://[bad&amp;amp;');
  });

  it('keeps multiline inline code intact and prevents block interruption on continuation lines', () => {
    const simple = textMarkdown('`one\ntwo`');
    expect(simple).toBe('`one\ntwo`');
    expect(marked.parse(simple, { async: false }).trim()).toBe('<p><code>one two</code></p>');

    const withList = textMarkdown('`one\n- two`');
    expect(marked.parse(withList, { async: false }).trim()).toBe('<p><code>one - two</code></p>');

    const withRule = textMarkdown('`one\n___\ntwo`');
    expect(marked.parse(withRule, { async: false }).trim()).toBe('<p><code>one ___ two</code></p>');

    const withTag = textMarkdown('`one\n<script>alert(1)</script>\ntwo`');
    expect(marked.parse(withTag, { async: false }).trim()).toBe(
      '<p><code>one &lt;script&gt;alert(1)&lt;/script&gt; two</code></p>',
    );

    const withTable = textMarkdown('`a | b\n:--- | ---\nc`');
    expect(marked.parse(withTable, { async: false }).trim()).toBe(
      '<p><code>a | b :--- | --- c</code></p>',
    );

    const fenced = textMarkdown('```js\nlet a;\n```');
    expect(marked.parse(fenced, { async: false })).not.toContain('<pre>');
    expect(textMarkdown('FVOCITOK0Z `one\ntwo`')).toBe('FVOCITOK0Z `one\ntwo`');
  });

  it('protects $x$ inside URLs before math parsing while keeping standalone math', () => {
    expect(textMarkdown('https://example.com/$x$/asset')).toBe('<https://example.com/$x$/asset>');
    const mixed = textMarkdown('See https://example.com/$x$/asset and $y + 1$.');
    expect(mixed).toBe('See <https://example.com/$x$/asset> and $y + 1$.');
    const html = marked.parse(mixed, { async: false });
    expect(html).toContain(
      '<a href="https://example.com/$x$/asset">https://example.com/$x$/asset</a> and $y + 1$.',
    );
  });
});
