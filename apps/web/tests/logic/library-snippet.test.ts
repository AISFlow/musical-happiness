import { describe, expect, it } from 'vitest';

import { formatAuthors, sliceHighlightedSnippet } from '../../src/lib/features/library/snippet.ts';

describe('sliceHighlightedSnippet', () => {
  it('slices multibyte Korean NFC snippets by Unicode code-point offsets without HTML', () => {
    const snippet = '비공개 협력사는 양자컴퓨팅 보고서를 작성했습니다.';
    const parts = sliceHighlightedSnippet(snippet, [
      { start: 0, end: 3 },
      { start: 9, end: 14 },
    ]);
    expect(parts.map(({ text, highlighted }) => [text, highlighted])).toEqual([
      ['비공개', true],
      [' 협력사는 ', false],
      ['양자컴퓨팅', true],
      [' 보고서를 작성했습니다.', false],
    ]);
  });

  it('normalizes unsorted, overlapping, and out-of-bounds highlight spans safely', () => {
    const parts = sliceHighlightedSnippet('<script>abc</script>', [
      { start: 8, end: 11 },
      { start: 1, end: 10 },
      { start: 50, end: 60 },
    ]);
    expect(parts.map((p) => p.text).join('')).toBe('<script>abc</script>');
    expect(parts.some((p) => p.highlighted && p.text.includes('script'))).toBe(true);
  });

  it('returns an empty list for empty snippets', () => {
    expect(sliceHighlightedSnippet('', [{ start: 0, end: 2 }])).toEqual([]);
  });
});

describe('formatAuthors', () => {
  it('formats family/given and institutional literal authors cleanly', () => {
    expect(
      formatAuthors([
        { family: 'Vaswani', given: 'Ashish' },
        { literal: 'Google Brain' },
        { family: 'Kim' },
      ]),
    ).toBe('Vaswani, Ashish; Google Brain; Kim');
  });
});
