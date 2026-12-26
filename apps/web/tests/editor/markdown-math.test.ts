import { describe, expect, it } from 'vitest';

import { markdownToBlocks } from '$lib/editor/markdown.ts';
import { validateDoc, type DocNode } from '$lib/editor/schema.ts';

const blocks = (markdown: string): DocNode[] => markdownToBlocks(markdown).content;
const valid = (content: DocNode[]): string[] => validateDoc({ type: 'doc', content });
const text = (value: string): DocNode => ({ type: 'text', text: value });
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

  const math = (latex: string): DocNode => ({ type: 'inlineMath', attrs: { latex } });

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
