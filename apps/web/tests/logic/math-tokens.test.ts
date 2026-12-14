import { describe, expect, it } from 'vitest';

import { LATEX } from '$lib/api/contract-bounds.ts';
import { hasMathTokens, parseMathTokens } from '$lib/logic/math-tokens.ts';

describe('math token scanner', () => {
  it('leaves plain text, currency, and escaped dollars untouched', () => {
    expect(parseMathTokens('Plain text without math')).toEqual([
      { kind: 'text', text: 'Plain text without math' },
    ]);
    expect(hasMathTokens('Tickets cost $5 and $10 each.')).toBe(false);
    expect(hasMathTokens('Price is $5.00/$10.00.')).toBe(false);
    expect(parseMathTokens('Escaped \\$x^2\\$ stays literal')).toEqual([
      { kind: 'text', text: 'Escaped $x^2$ stays literal' },
    ]);
    expect(hasMathTokens('Escaped \\$x^2\\$ stays literal')).toBe(false);
  });

  it('parses inline and display math accurately', () => {
    expect(parseMathTokens('Euler: $e^{i\\pi} + 1 = 0$.')).toEqual([
      { kind: 'text', text: 'Euler: ' },
      { kind: 'inline', latex: 'e^{i\\pi} + 1 = 0', raw: '$e^{i\\pi} + 1 = 0$' },
      { kind: 'text', text: '.' },
    ]);

    expect(parseMathTokens('Before\n$$\n\\int_0^1 x^2\\,dx\n$$\nAfter')).toEqual([
      { kind: 'text', text: 'Before\n' },
      { kind: 'display', latex: '\\int_0^1 x^2\\,dx', raw: '$$\n\\int_0^1 x^2\\,dx\n$$' },
      { kind: 'text', text: '\nAfter' },
    ]);

    expect(hasMathTokens('Inline $a^2 + b^2 = c^2$ here')).toBe(true);
    expect(hasMathTokens('$$\\sum_{k=1}^n k$$')).toBe(true);
  });

  it('strictly ignores inline code spans and fenced code blocks', () => {
    const inlineCode = 'Use `$x^2$` or ``$$y^2$$`` inside code.';
    expect(hasMathTokens(inlineCode)).toBe(false);
    expect(parseMathTokens(inlineCode)).toEqual([{ kind: 'text', text: inlineCode }]);

    const fenced = [
      'Before',
      '```tex',
      '$x^2 + y^2$',
      '$$\\frac{1}{2}$$',
      '```',
      'After $z^2$',
    ].join('\n');
    expect(parseMathTokens(fenced)).toEqual([
      { kind: 'text', text: 'Before\n```tex\n$x^2 + y^2$\n$$\\frac{1}{2}$$\n```\nAfter ' },
      { kind: 'inline', latex: 'z^2', raw: '$z^2$' },
    ]);

    const tildeFence = '~~~\n$$a+b$$\n~~~';
    expect(hasMathTokens(tildeFence)).toBe(false);
  });

  it('handles escaped dollar inside math and preserves unclosed delimiters', () => {
    expect(parseMathTokens('$\\$5 + \\$10$')).toEqual([
      { kind: 'inline', latex: '\\$5 + \\$10', raw: '$\\$5 + \\$10$' },
    ]);
    expect(hasMathTokens('Unclosed $$x^2 without end')).toBe(false);
    expect(hasMathTokens('Word$x^2$word')).toBe(false);
  });

  it('enforces LATEX.maxChars uniformly for inline and display math', () => {
    const atLimit = 'x'.repeat(LATEX.maxChars);
    const overLimit = 'x'.repeat(LATEX.maxChars + 1);
    expect(hasMathTokens(`$${atLimit}$`)).toBe(true);
    expect(hasMathTokens(`$${overLimit}$`)).toBe(false);
    expect(hasMathTokens(`$$${atLimit}$$`)).toBe(true);
    expect(hasMathTokens(`$$${overLimit}$$`)).toBe(false);
  });
});
