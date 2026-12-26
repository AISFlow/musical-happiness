import { describe, expect, it } from 'vitest';

import { buildAttachmentLookup } from '$lib/editor/attachments-markdown.ts';
import { markdownCopyOf } from '$lib/editor/markdown-copy.ts';
import { markdownToBlocks } from '$lib/editor/markdown.ts';
import { validateDoc, type DocNode } from '$lib/editor/schema.ts';

const blocks = (markdown: string): DocNode[] => markdownToBlocks(markdown).content;
const valid = (content: DocNode[]): string[] => validateDoc({ type: 'doc', content });
const text = (value: string): DocNode => ({ type: 'text', text: value });
const math = (latex: string): DocNode => ({ type: 'inlineMath', attrs: { latex } });
const line = (...content: DocNode[]): DocNode => ({ type: 'paragraph', content });

describe('Markdown math conversion', () => {
  it('converts inline and display math in Markdown while ignoring code spans, code blocks, and escaped dollars', () => {
    const markdown = [
      'Inline $e^{i\\pi}+1=0$, code `$x^2$`, escaped \\$y^2\\$.',
      '',
      '$$\\int_0^1 x^2\\,dx$$',
      '',
      '```tex',
      '$z^2$',
      '```',
    ].join('\n');
    const converted = blocks(markdown);
    expect(valid(converted)).toEqual([]);
    expect(converted).toEqual([
      line(
        text('Inline '),
        { type: 'inlineMath', attrs: { latex: 'e^{i\\pi}+1=0' } },
        text(', code '),
        { type: 'text', text: '$x^2$', marks: [{ type: 'code' }] },
        text(', escaped $y^2$.'),
      ),
      { type: 'blockMath', attrs: { latex: '\\int_0^1 x^2\\,dx' } },
      { type: 'codeBlock', attrs: { language: 'tex' }, content: [text('$z^2$')] },
    ]);
  });

  it.each<[string, string, DocNode[]]>([
    ['backslashes', '집합 $\\{1,2\\}$ 하나', [text('집합 '), math('\\{1,2\\}'), text(' 하나')]],
    ['what would be marks', '$a*b*c_1_$.', [math('a*b*c_1_'), text('.')]],
    ['a dollar behind a backslash', '$x^2 \\$$', [math('x^2 \\$')]],
    ['two signs in a line', 'so $$\\{a\\}$$ is', [text('so '), math('\\{a\\}'), text(' is')]],
    ['one right after a letter written out', '\\*$x$', [text('*'), math('x')]],
  ])('reads a formula with %s as it is written', (_kind, markdown, content) => {
    expect(blocks(markdown)).toEqual([line(...content)]);
  });

  it.each([
    'It costs $5 and $6.',
    'US$5$ each',
    '$5$6',
    '$HOME/bin:$PATH',
    'a $ b $ c',
    'one $ alone',
    '5$x$',
  ])('reads no formula in %j', (markdown) => {
    expect(blocks(markdown)).toEqual([line(text(markdown))]);
  });

  it('reads the marks between amounts of money', () => {
    expect(blocks('US$5 *or* 6$')).toEqual([
      line(text('US$5 '), { type: 'text', text: 'or', marks: [{ type: 'italic' }] }, text(' 6$')),
    ]);
    expect(blocks('US$5\\*b*c*$')).toEqual([
      line(text('US$5*b'), { type: 'text', text: 'c', marks: [{ type: 'italic' }] }, text('$')),
    ]);
  });
});

describe('a formula of several lines, copied as Markdown and read back', () => {
  const copied = (...content: DocNode[]): string =>
    markdownCopyOf(content, {
      person: () => '',
      page: () => undefined,
      attachments: buildAttachmentLookup([]),
    });
  const formula = (latex: string): DocNode => ({ type: 'blockMath', attrs: { latex } });
  const around = (latex: string): DocNode[] => [line(text('a')), formula(latex), line(text('b'))];

  it.each<[string, string, string]>([
    ['a blank line', 'x\n\ny', 'x\ny'],
    ['a line of spaces', 'x\n  \t\ny', 'x\ny'],
    ['lines that start with signs', 'x\n+ y\n- z', 'x + y - z'],
    ['a sign after a blank line', 'x\r\n\r\n+ y', 'x + y'],
    [
      'a sign further in',
      '\\begin{aligned}\n  x &= a\\\\\n  + b\n\\end{aligned}',
      '\\begin{aligned} x &= a\\\\ + b \\end{aligned}',
    ],
    ['a star, a hash and a quote', 'x\n* y\n# z\n> w', 'x * y # z > w'],
    ['a number of a list', 'x =\n1. + y', 'x = 1. + y'],
    ['signs that underline a title', 'x\n=\ny', 'x = y'],
    ['a rule and a fence', 'x\n---\n```\ny', 'x --- ``` y'],
    ['a row of a table', 'a | b\n--|--\nc', 'a | b --|-- c'],
    ['a tag', 'x\n<p\ny', 'x <p y'],
    ['a comment before a sign', 'x % one\n+ 5\\% % two\n\\\\% three\n+ z', 'x + 5\\% \\\\ + z'],
  ])('stays one formula with %s', (_kind, latex, read) => {
    expect(copied(...around(latex))).toBe(`a\n\n$$${read}$$\n\nb\n`);
    expect(blocks(copied(...around(latex)))).toEqual(around(read));
    expect(blocks(copied(...around(read)))).toEqual(around(read));
  });

  it.each([
    '\\begin{aligned}\n  x &= a \\\\\n    &= b\n\\end{aligned}',
    'x % one\n= y',
    '+ x\n\\quad - y',
  ])('keeps the lines of %j', (latex) => {
    expect(blocks(copied(...around(latex)))).toEqual(around(latex));
  });

  it('is nothing without a sign in it', () => {
    expect(copied(...around(' \n '))).toBe('a\n\nb\n');
  });

  it('holds what is behind a comment in a line and in a cell too', () => {
    expect(copied(line(math('x % one\n+ y')))).toBe('$x + y$\n');
    const cell = (...content: DocNode[]): DocNode => ({ type: 'tableCell', content });
    const row: DocNode = { type: 'tableRow', content: [cell(formula('x % one\n+ y'))] };
    expect(copied({ type: 'table', content: [row] })).toContain('| $x + y$ |');
  });
});
