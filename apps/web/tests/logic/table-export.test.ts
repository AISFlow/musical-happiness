/**
 * The cards of a view as a table a reader pastes elsewhere (logic/table-export.ts,
 * logic/view-rows.ts, logic/view-markdown.ts): what a text may hold without
 * breaking out of its cell, being run or being read as a mark, which columns are
 * written and in which order, and the names of the people and files a card holds.
 */
import { describe, expect, it, vi } from 'vitest';

import { CSV_BOM, csvText } from '$lib/logic/csv.ts';
import { clipboardCsv, markdownTable, viewTableText } from '$lib/logic/table-export.ts';
import { markdownText } from '$lib/logic/view-markdown.ts';
import type { RowsBoard } from '$lib/logic/view-rows.ts';
import {
  setCardProperty,
  type BoardView,
  type Card,
  type PropertyTemplate,
  type PropertyValue,
} from '$lib/logic/wire.ts';

import { createTestCard } from './support/factory.ts';

describe('a table as CSV for the clipboard', () => {
  it('quotes what a cell cannot hold bare, and guards what would run as a formula', () => {
    const csv = clipboardCsv([
      ['Title', 'Note', 'Hours'],
      ['He said "go", then left', 'two\nlines', 3.5],
      ['=HYPERLINK("https://evil.test")', '@SUM(A1)', -2],
    ]);
    expect(csv).toBe(
      [
        '"Title","Note","Hours"',
        '"He said ""go"", then left","two lines",3.5',
        `"'=HYPERLINK(""https://evil.test"")","'@SUM(A1)",-2`,
      ].join('\r\n'),
    );
  });

  it.each([
    ['at its start, after a line break', '\n=SUM(A1:A2)', `"' =SUM(A1:A2)"`],
    ['at its start, after a tab', '\t+1+1', `"' +1+1"`],
    ['on a line of its own', 'ok\r\n=1+1\nend', '"ok =1+1 end"'],
    ['behind a tab', 'ok\t=1+1', '"ok =1+1"'],
    ['behind a line separator', 'ok\u2028@SUM(A1)', '"ok @SUM(A1)"'],
  ])('gives a paste no cell of its own for a formula %s', (_, text, cell) => {
    expect(clipboardCsv([['Title', text]])).toBe(`"Title",${cell}`);
  });

  it('leaves the file of the view its line breaks', () => {
    expect(csvText([['two\nlines']])).toBe(`${CSV_BOM}"two\nlines"\r\n`);
  });

  it('has no byte order mark, which a paste would put into the first cell', () => {
    expect(clipboardCsv([['제목']])).toBe('"제목"');
    expect(clipboardCsv([['제목']])).not.toContain(CSV_BOM);
  });
});

describe('a table as Markdown', () => {
  it('keeps a pipe, a backslash and a line break inside their cell', () => {
    const table = markdownTable([
      ['Title', 'Note'],
      ['a | b', 'one\r\n\r\ntwo\u2028three'],
      ['ends with \\', '\\|'],
    ]);
    expect(table.split('\n')).toEqual([
      '| Title | Note |',
      '| --- | --- |',
      '| a \\| b | one<br>two<br>three |',
      '| ends with \\\\ | \\\\\\| |',
    ]);
  });

  it('puts a column of numbers to the right, not one with a text in it or with nothing', () => {
    const [, marks, first] = markdownTable([
      ['Title', 'Hours', 'Mixed', 'Empty'],
      ['a', 3, 1, ''],
      ['b', '', 'two', ''],
    ]).split('\n');
    expect(marks).toBe('| --- | ---: | --- | --- |');
    expect(first).toBe('| a | 3 | 1 |  |');
  });

  it('is nothing without a heading', () => {
    expect(markdownTable([])).toBe('');
  });
});

describe('a text in Markdown', () => {
  it.each([
    ['a link', '[here](https://evil.test)', '\\[here\\](https://evil.test)'],
    ['a picture', '![x](y)', '!\\[x\\](y)'],
    ['HTML', '<img src=x>', '\\<img src=x>'],
    ['emphasis', '*bold* ~~gone~~ `code`', '\\*bold\\* \\~\\~gone\\~\\~ \\`code\\`'],
    ['an entity', 'R&amp;D &#124; R&D', 'R\\&amp;D \\&#124; R&D'],
    ['an underscore at the edge of a word alone', '_a_ snake_case', '\\_a\\_ snake_case'],
  ])('escapes %s', (_, text, escaped) => {
    expect(markdownText(text, ' ')).toBe(escaped);
  });

  it('stays quick over a long run of blanks', () => {
    const long = `a${' '.repeat(200_000)}b`;
    expect(markdownText(long, ' ')).toBe(long);
  });
});

const TEMPLATES: PropertyTemplate[] = [
  { id: 'hours', name: 'Hours', type: 'number', options: [] },
  { id: 'owner', name: 'Owner', type: 'person', options: [] },
  { id: 'paper', name: 'Paper', type: 'file', options: [] },
  { id: 'hidden', name: 'Hidden', type: 'text', options: [] },
];

function card(title: string, properties: Record<string, PropertyValue>): Card {
  const made = createTestCard();
  made.title = title;
  for (const [id, value] of Object.entries(properties)) setCardProperty(made, id, value);
  return made;
}

function boardWith(files: (fileId: string) => Promise<{ name: string }>) {
  const learnUsers = vi.fn(() => Promise.resolve());
  const report = vi.fn();
  const board: RowsBoard = {
    boardId: 'board',
    board: { cardProperties: TEMPLATES },
    cardsById: new Map(),
    workspace: {
      locale: 'en',
      regional: { timeZone: 'Asia/Seoul', hourCycle: 'h23' },
      me: undefined,
      backend: { fileDetails: (_, fileId) => files(fileId) },
      user: () => undefined,
      learnUsers,
      report,
    },
  };
  return { board, learnUsers, report };
}

const view = {
  fields: {
    viewType: 'table',
    shownProperties: ['paper', 'owner', 'hours'],
    filter: { operation: 'and', filters: [] },
    sort: [],
  },
} as unknown as BoardView;
const words = { title: 'Name', unknownPerson: 'Unknown', deletedPerson: 'Deleted' };

describe('the cards of a view as a table', () => {
  it('have the columns the view shows, in its order, with people and files by name', async () => {
    const { board, learnUsers } = boardWith((fileId) => Promise.resolve({ name: `${fileId}.pdf` }));
    const cards = [card('First', { hours: '3', owner: 'user-9', paper: 'file-1', hidden: 'no' })];
    expect(await viewTableText(board, view, cards, words, 'markdown')).toBe(
      [
        '| Name | Paper | Owner | Hours |',
        '| --- | --- | --- | ---: |',
        '| First | file-1.pdf | Unknown | 3 |',
      ].join('\n'),
    );
    expect(learnUsers).toHaveBeenCalledWith(expect.arrayContaining(['user-9']));
  });

  it('are written without the name of a file that is gone, and any other failure is told', async () => {
    const gone = Object.assign(new Error('gone'), { status: 404 });
    const down = Object.assign(new Error('down'), { status: 503 });
    const { board, report } = boardWith((fileId) =>
      Promise.reject(fileId === 'gone' ? gone : down),
    );
    const cards = [card('First', { paper: 'gone' }), card('Second', { paper: 'down' })];
    const table = await viewTableText(board, view, cards, words, 'csv');
    expect(table.split('\r\n')).toHaveLength(3);
    expect(report).toHaveBeenCalledExactlyOnceWith('load', down);
  });
});
