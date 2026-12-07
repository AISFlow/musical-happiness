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
});
