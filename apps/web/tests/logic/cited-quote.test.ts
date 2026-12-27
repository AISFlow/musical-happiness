/** An annotation as a cited quote (features/library/cited-quote.ts), and as Markdown reads it back. */
import { describe, expect, it } from 'vitest';

import { readMarkdown } from '$lib/editor/markdown-paste.ts';
import { citedQuote, quoteMarkdown } from '$lib/features/library/cited-quote.ts';
import { findCitations } from '$lib/editor/citations.ts';

const PAPER = { citekey: 'kim2026', title: 'Attention', authors: [], year: 2026 };
const mark = (text: string | null, comment: string | null, pageLabel: string | null = '12') => ({
  text,
  comment,
  pageLabel,
  position: { pageIndex: 3 },
});

describe('a cited quote', () => {
  it.each([
    ['a highlight', mark('deep\n nets', null), '> "deep nets" (p. 12) [@kim2026]'],
    [
      'a highlight with a note of two paragraphs, by its place in the file',
      mark('nets', 'why\nso?\n\nand', ' '),
      '> "nets" (p. 4) [@kim2026]\n\nwhy so?\n\nand',
    ],
    ['a note alone', mark(null, 'check'), 'check (p. 12) [@kim2026]'],
    ['a mark without words', mark('', null), '(p. 12) [@kim2026]'],
  ])('is of %s', (_, annotation, markdown) => {
    expect(quoteMarkdown(citedQuote(annotation, PAPER))).toBe(markdown);
  });

  it.each(['# *a* [@other2020] <b>x</b> `c`', '1. one', '- two', '> three', '+ four | 5'])(
    'reads back as it was written: %s',
    (note) => {
      const blocks = citedQuote(mark(note, note), PAPER);
      const read = readMarkdown(quoteMarkdown(blocks));
      const texts = JSON.stringify(read).match(/"text":"(?:[^"\\]|\\.)*"/g) ?? [];
      const said = texts.map((one) => (JSON.parse(`{${one}}`) as { text: string }).text).join('');
      expect(said).toContain(`"${note}" (p. 12) [@kim2026]`);
      expect(said.endsWith(note)).toBe(true);
      expect(findCitations(said).at(0)?.items).toBeDefined();
    },
  );
});
