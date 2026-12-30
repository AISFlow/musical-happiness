/**
 * How long a document in the studio is: its pages and minutes, how much of it each section is,
 * and how far it is from the goal; and the file its text is saved as.
 */
import { describe, expect, it } from 'vitest';

import {
  lengthOf,
  matchingSections,
  progressOf,
  sectionsOf,
  TARGET_MAX,
  targetOf,
} from '$lib/features/document-studio/studio-budget.ts';
import type { Block } from '$lib/features/document-studio/studio-blocks.ts';
import { markdownHeadings, statsOf } from '$lib/features/document-studio/studio-outline.ts';
import {
  documentMarkdown,
  snapshotFormats,
  snapshotOf,
} from '$lib/features/document-studio/studio-snapshot.ts';

const lengthOfText = (text: string) => lengthOf(statsOf(true, [text]), [text]);

describe('the length of a document', () => {
  it.each([
    ['nothing', '', 0, 0],
    ['blank lines', ' \n\n ', 0, 0],
    ['a word', '글', 1, 1],
    ['350 words, a page of them', 'word '.repeat(350).trimEnd(), 1, 2],
    ['one word more', 'word '.repeat(351).trimEnd(), 2, 2],
    ['1,800 letters of Hangul, a page of them', '가'.repeat(1800), 1, 4],
    ['one letter more', '가'.repeat(1801), 2, 4],
    ['letters and words of two scripts', `${'가'.repeat(500)} ${'word '.repeat(220)}`, 1, 2],
    ['marks alone', '— ※', 1, 1],
  ])('is guessed of %s', (_, text, pages, minutes) => {
    expect(lengthOfText(text)).toEqual({ pages, minutes });
    expect(lengthOfText(text.normalize('NFD'))).toEqual({ pages, minutes });
  });
});

describe('the sections of a document', () => {
  it('are as long as what is under them, the sections inside with it', () => {
    const text = 'before\n# One\n12345\n## Half\n1234567890\n# Two\n';
    const sections = sectionsOf(true, markdownHeadings(text), [text]);
    // 41 characters: 5 + 5 of "One", 7 + 10 of "Half" in it, 5 of "Two"; 6 stand before them.
    const whole = statsOf(true, [text]).characters;
    expect(sections.map(({ text: name, share }) => [name, share])).toEqual([
      ['One', Math.round((27 / whole) * 100)],
      ['Half', Math.round((17 / whole) * 100)],
      ['Two', Math.round((5 / whole) * 100)],
    ]);
  });

  it('are found in a text with the line ends of Windows, by their place in it', () => {
    const text = '# One\r\n\r\ntext\r\n## Two\r\n';
    const found = markdownHeadings(text).map(({ text: name, at }) => [
      name,
      text.slice(at, at + 3),
    ]);
    expect(found).toEqual([
      ['One', '# O'],
      ['Two', '## '],
    ]);
    expect(statsOf(true, [text]).paragraphs).toBe(2);
  });

  it('are counted by paragraph in a Word or Hangul document', () => {
    const headings = [
      { level: 2, text: '가', at: 0 },
      { level: 1, text: '나', at: 2 },
    ];
    const sections = sectionsOf(false, headings, ['가', '12', '나', '123456']);
    expect(sections.map((section) => section.share)).toEqual([30, 70]);
  });

  it('are found by a part of the heading, whatever its case and how it is composed', () => {
    const headings = ['Introduction', '서론'].map((text, at) => ({ level: 1, text, at, share: 0 }));
    const found = (query: string) => matchingSections(headings, query).map((one) => one.text);
    expect(found(' DUCT ')).toEqual(['Introduction']);
    expect(found('서'.normalize('NFD'))).toEqual(['서론']);
    expect(matchingSections(headings, ' ')).toBe(headings);
    expect(found('none')).toEqual([]);
  });
});

describe('the goal', () => {
  const stats = { characters: 1999, words: 300, paragraphs: 1 };

  it('says what is left and what is over, and 100% only of one that is met', () => {
    const chars = (target: number) => progressOf({ unit: 'chars', target }, stats);
    expect(chars(2000)).toMatchObject({ current: 1999, percent: 99, remaining: 1, overBy: 0 });
    expect(chars(1999)).toMatchObject({ percent: 100, remaining: 0, overBy: 0 });
    expect(progressOf({ unit: 'words', target: 200 }, stats)).toEqual({
      current: 300,
      target: 200,
      percent: 150,
      remaining: 0,
      overBy: 100,
    });
  });

  it.each([
    ['12,000', 12_000],
    [' ３００ ', 300],
    ['', undefined],
    ['0', undefined],
    ['-5', undefined],
    ['1.5', undefined],
    ['1,5', undefined],
    ['12.000', undefined],
    ['0x10', undefined],
    ['1e3', undefined],
    ['many', undefined],
    [String(TARGET_MAX + 1), undefined],
  ])('is read from what is typed: "%s"', (typed, target) => {
    expect(targetOf(typed)).toBe(target);
  });
});

describe('the file its text is saved as', () => {
  const block = (level: number, row?: number, column = 0, table = 1) =>
    ({
      part: 's0',
      level,
      cell: row === undefined ? undefined : { table, row, column },
    }) as unknown as Block;

  it('is what a text file is, and either of text or Markdown for a document', () => {
    expect(snapshotFormats(true, 'a.MD')).toEqual(['md']);
    expect(snapshotFormats(true, 'a.txt')).toEqual(['txt']);
    expect(snapshotFormats(false, 'a.docx')).toEqual(['txt', 'md']);
  });

  it('has the headings and tables of a document in Markdown, its own marks escaped', () => {
    const blocks = [
      block(1),
      block(0),
      block(0),
      block(0),
      block(0, 0),
      block(0, 1),
      block(0, 1, 1),
    ];
    const texts = ['A *title*', '# no heading', '1. no list', '', 'one | cell', 'a', 'b\nc'];
    expect(documentMarkdown(blocks, texts)).toBe(
      [
        '# A \\*title\\*',
        '\\# no heading',
        '1\\. no list',
        '| one \\| cell |  |\n| --- | --- |\n| a | b<br>c |\n',
      ].join('\n\n'),
    );
    expect(documentMarkdown([], [])).toBe('');
    const ends = ['Ticket #', 'C#', '##'];
    expect(
      documentMarkdown(
        ends.map(() => block(2)),
        ends,
      ),
    ).toBe('## Ticket \\#\n\n## C#\n\n## \\##\n');
  });

  it('is named after the document, and after the version where an older one is shown', async () => {
    const shown = { name: '보고서: 초안.docx', isText: false, blocks: [block(1)], texts: ['제목'] };
    const now = snapshotOf({ ...shown, version: undefined }, 'md');
    expect([now.name, now.blob.type, await now.blob.text()]).toEqual([
      '보고서_ 초안.md',
      'text/markdown;charset=utf-8',
      '# 제목\n',
    ]);
    const older = snapshotOf({ ...shown, version: 3 }, 'txt');
    expect([older.name, await older.blob.text()]).toEqual(['보고서_ 초안 (v3).txt', '제목']);
    const long = snapshotOf({ ...shown, name: `${'가'.repeat(84)}.docx`, version: 12 }, 'md');
    expect(long.name).toMatch(/^가{80,} \(v12\)\.md$/);
  });
});
