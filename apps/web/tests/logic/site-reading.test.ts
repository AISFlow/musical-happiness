/** What a published page says of itself, its Markdown, and where a search opens it. */
import { getSchema } from '@tiptap/core';
import { describe, expect, it } from 'vitest';

import { docStats } from '$lib/editor/doc-stats.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { sectionRead } from '$lib/features/public-site/page-sections.svelte.ts';
import { sectionHolding } from '$lib/features/public-site/site-outline.ts';
import { pageMarkdown, readingOf } from '$lib/features/public-site/site-reading.ts';
import { excerpt, markWords, searchWords } from '$lib/features/public-site/site-snippet.ts';
import type { TextPart } from '$lib/logic/wiki-text-match.ts';

import {
  bullets,
  code,
  doc,
  fileBlock,
  heading,
  image,
  item,
  lineBreak,
  math,
  mathBlock,
  mention,
  paragraph,
  reference,
  suggestedInsert,
  text,
  toggle,
} from '../support/body-docs.ts';

const schema = getSchema(bodyExtensions());
const PAGE = '01930000-0000-7000-8000-00000000a001';
const FILE = '01930000-0000-7000-8000-00000000f001.png';

describe('how long a page takes to read', () => {
  it.each<[string, DocNode]>([
    ['nothing', doc(paragraph())],
    ['English', doc(paragraph(text("Don't ship 3.14 of a well-known plan. ".repeat(80))))],
    ['Korean', doc(heading(1, text('오늘')), paragraph(text('할 일을 적는다 '.repeat(200))))],
    ['Hangul typed in parts', doc(paragraph(text('한글'.normalize('NFD'))))],
    ['Japanese, Chinese and an emoji', doc(paragraph(text('計画を書く。中文 👍')))],
    [
      'what is no text',
      doc(
        bullets(item(paragraph(text('cd'), lineBreak(), text('ef')))),
        toggle([text('gh')], code('js', 'i\nj')),
        paragraph(text('k'), mention(PAGE), text('l'), math('x^2')),
      ),
    ],
  ])('is counted as the editor counts it: %s', (_, body) => {
    const { characters, words, minutes } = docStats(schema.nodeFromJSON(body));
    expect(readingOf(body)).toEqual({ characters, words, minutes });
  });

  it('has a word that a Korean ending stands on, and the ending', () => {
    const body = doc(paragraph(text('Svelte5를 '.repeat(220))));
    expect(readingOf(body)).toMatchObject({ words: 220, minutes: 2 });
  });

  it('is nothing for a body that is no document', () => {
    for (const body of [null, 'text', { type: 'doc', content: [null, 3] }]) {
      expect(readingOf(body)).toEqual({ characters: 0, words: 0, minutes: 0 });
    }
  });
});

describe('a page as Markdown', () => {
  const names = {
    person: () => 'Somebody',
    page: (id: string) =>
      id === PAGE ? { title: 'Other', href: 'https://x.test/s/a/1' } : undefined,
    file: 'File',
    image: 'Image',
    fileUrl: (id: string) => (id === FILE ? `https://x.test/files/${id}` : undefined),
  };

  it('has its title, and links that open elsewhere', () => {
    const body = doc(
      heading(2, text('Tools')),
      paragraph(text('See '), reference(PAGE)),
      bullets(item(paragraph(text('one')), image(FILE, 'A plan'))),
      fileBlock(FILE),
      fileBlock('gone'),
    );
    expect(pageMarkdown('Week *1* #', body, names)).toBe(
      [
        String.raw`# Week \*1\* \#`,
        '## Tools',
        'See [Other](https://x.test/s/a/1)',
        `- one\n\n  [A plan](https://x.test/files/${FILE})`,
        `[File](https://x.test/files/${FILE})`,
        'File\n',
      ].join('\n\n'),
    );
  });

  it.each([null, 'text', { type: 'doc', content: [{ type: 'unheard' }] }])(
    'is its title alone for a body the page does not draw: %j',
    (body) => {
      expect(pageMarkdown('Week', body, names)).toBe('# Week\n');
    },
  );
});

describe('the section being read', () => {
  /** What is read in a window of 800 on a page of 3000 whose headings are at `tops`. */
  const read = (tops: number[], scrolled: number, whole = 3000) =>
    sectionRead(
      { scrolled, shown: 800, whole },
      80,
      tops.map((top) => top - scrolled),
    );
  const TOPS = [200, 900, 2100, 2500, 2700];

  it('is the last heading come up to the top of the window', () => {
    expect([0, 819, 820, 2019].map((scrolled) => read(TOPS, scrolled))).toEqual([1, 1, 2, 2]);
  });

  it('is the heading gone to, however near the end the page brings it up', () => {
    const goneTo = (tops: number[]) => tops.map((top) => read(tops, top - 80));
    expect(goneTo(TOPS.slice(0, 3))).toEqual([1, 2, 3]);
    expect(goneTo([200, 1500, 1900, 2200])).toEqual([1, 2, 3, 4]);
  });

  it('is each of the headings the page ends too soon for, on the way to its end', () => {
    // The third comes up at 2020; the fourth and fifth never do.
    expect([2020, 2100, 2160, 2200].map((scrolled) => read(TOPS, scrolled))).toEqual([3, 4, 5, 5]);
    // Drawn past its end by a finger.
    expect(read(TOPS, 2260)).toBe(5);
    expect(read([300, 500], 0, 900)).toBe(1);
    expect(read([300, 500], 100, 900)).toBe(2);
  });

  it('is the lowest heading come up, whichever of two columns has it', () => {
    // The fourth is the first of the second column, beside the first three.
    expect([20, 419, 420, 819, 820].map((at) => read([100, 900, 1300, 500, 1600], at))).toEqual([
      1, 1, 4, 4, 2,
    ]);
    expect(read([300, 300, 900], 400)).toBe(2);
  });

  it('is none where the page does not scroll', () => {
    expect(read([200, 400], 0, 800)).toBe(0);
  });
});

describe('a page found by a search', () => {
  const said = (parts: TextPart[]) =>
    parts.map(({ text, matched }) => (matched ? `[${text}]` : text)).join('');

  it('has every word marked, each letter once', () => {
    const marked = (value: string, query: string) => said(markWords(value, searchWords(query)));
    expect(marked('Onboarding the board', 'BOARD on')).toBe('[On][board]ing the [board]');
    expect(marked('온보딩 안내', ' 안내  온보딩 안내 ')).toBe('[온보딩] [안내]');
    expect(marked('A <b>word</b>', '<b>')).toBe('A [<b>]word</b>');
    expect(marked('Nothing', 'else')).toBe('Nothing');
    // The server looks for the first eight.
    expect(marked('eight nine', '1 2 3 4 5 6 7 eight nine')).toBe('[eight] nine');
  });

  it('shows the text from shortly before the first word', () => {
    const long = `${'Everything else that is said first. '.repeat(2)}Then the checklist of the week`;
    expect(said(excerpt(long, ['checklist']))).toBe(
      '…that is said first. Then the [checklist] of the week',
    );
    expect(said(excerpt('The checklist', ['checklist']))).toBe('The [checklist]');
    expect(said(excerpt(long, ['absent']))).toBe(long);
    expect(said(excerpt(`${'가'.repeat(50)}목록`, ['목록']))).toBe(`…${'가'.repeat(32)}[목록]`);
  });

  it('opens at the first section that has the most of the words', () => {
    const body = doc(
      paragraph(text('The guide')),
      heading(2),
      heading(2, text('Tools')),
      paragraph(text('A checklist')),
      heading(2, text('Checklist')),
      bullets(item(paragraph(text('of the TOOLS')))),
    );
    expect(sectionHolding(body, ['checklist'])).toBe(1);
    expect(sectionHolding(body, ['of', 'tools'])).toBe(2);
    expect(sectionHolding(body, ['guide'])).toBeUndefined();
    expect(sectionHolding(body, ['absent'])).toBeUndefined();
  });

  it('is found by what the server searches: its formulas, and no suggested insertion', () => {
    const body = doc(
      heading(2, text('Derivation')),
      mathBlock(String.raw`\lambda + 1`),
      heading(2, text('Terms')),
      paragraph(text('With '), math(String.raw`\mu`), text(' set'), lineBreak(), text('up')),
      heading(2, text('Later')),
      paragraph(text('maybe', suggestedInsert)),
    );
    expect(sectionHolding(body, ['lambda'])).toBe(0);
    expect(sectionHolding(body, ['mu'])).toBe(1);
    expect(sectionHolding(body, ['setup'])).toBeUndefined();
    expect(sectionHolding(body, ['maybe'])).toBeUndefined();
    expect(sectionHolding({ type: 'doc', content: [null, ...(body.content ?? [])] }, ['mu'])).toBe(
      1,
    );
  });
});
