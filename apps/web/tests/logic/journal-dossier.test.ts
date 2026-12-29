/** Entries of a journal as a file for the record: the dossier in Markdown and the rows of its index. */
import { expect, it } from 'vitest';

import { CSV_BOM, csvText } from '$lib/logic/csv.ts';
import {
  dossierBlocks,
  dossierMarkdown,
  dossierRows,
  type DossierEntry,
} from '$lib/logic/journal-dossier.ts';

const named = (...labels: string[]) => labels.map((label) => ({ key: label.toLowerCase(), label }));
const entry = (over: Partial<DossierEntry>): DossierEntry => ({
  id: 'e1',
  title: 'Gel run',
  recorded: '2026-12-01 09:30',
  updated: '2026-12-02 10:00',
  author: undefined,
  sealCount: 0,
  tags: [],
  references: [],
  markdown: '',
  ...over,
});
const WORDS = {
  contents: 'Contents',
  entries: 'Entries',
  tagIndex: 'Tag index',
  referenceIndex: 'Reference index',
  tags: 'Tags',
  references: 'References',
  author: (name: string) => `By ${name}`,
  sealed: (count: number) => `Sealed: ${count}`,
};

it('writes the contents, the entries and an index of what they share', () => {
  const entries = [
    entry({
      author: 'Kim',
      sealCount: 2,
      tags: named('pcr', 'gel'),
      references: named('Protocol A'),
      markdown: 'Bands at **300 bp**.',
    }),
    entry({ id: 'e2', title: 'Repeat', recorded: '2026-12-03 11:00', tags: named('pcr') }),
  ];
  expect(dossierMarkdown({ title: 'Bench', facts: ['Entries: 2'], entries }, WORDS)).toBe(`# Bench

- Entries: 2

## Contents

1. [2026-12-01 09:30 · Gel run](#entry-1)
2. [2026-12-03 11:00 · Repeat](#entry-2)

## Entries

<a id="entry-1"></a>

### 2026-12-01 09:30 · Gel run

- By Kim
- Sealed: 2
- Tags: #pcr, #gel
- References: [[Protocol A]]

Bands at **300 bp**.

---

<a id="entry-2"></a>

### 2026-12-03 11:00 · Repeat

- Tags: #pcr

## Tag index

- #gel: [1](#entry-1)
- #pcr: [1](#entry-1), [2](#entry-2)

## Reference index

- [[Protocol A]]: [1](#entry-1)
`);
});

it('lets no title, name or tag write marks or HTML, and leaves out an empty index', () => {
  const hostile = '<img src=x onerror=y>](z)\n# *Big*';
  const written = dossierMarkdown(
    { title: hostile, facts: [hostile], entries: [entry({ title: hostile, author: hostile })] },
    WORDS,
  );
  // What is left once the anchor of the entry and what is escaped are taken out.
  const bare = ['<a id="entry-1"></a>', '\\<', '\\*'].reduce(
    (text, safe) => text.replaceAll(safe, ''),
    written,
  );
  expect(bare).not.toContain('<');
  expect(bare).not.toContain('*');
  expect(written).not.toContain('\n# \\*');
  expect(written).toContain('\\]');
  expect(written).not.toContain('index');
});

it('ends a heading with the signs of its title, and has none for a blank one', () => {
  const titled = [entry({ title: 'Primer #' }), entry({ title: '  ' })];
  const written = dossierMarkdown({ title: 'Lab ##', facts: [], entries: titled }, WORDS);
  expect(written).toContain('# Lab \\##\n');
  expect(written).toContain('### 2026-12-01 09:30 · Primer \\#\n');
  expect(written).toMatch(/^### 2026-12-01 09:30$/m);
});

it('puts the headings of a text below the title of its entry, and links in place of its files', () => {
  const heading = (level: number) => ({ type: 'heading', attrs: { level } });
  const image = (fileId: string, alt: string) => ({ type: 'image', attrs: { fileId, alt } });
  const fileOf = (id: string) => ({
    name: `${id}.png`,
    href: id === 'gone' ? undefined : `/${id}`,
  });
  const content = [heading(3), image('a', ' '), image('b', 'Lane 3'), image('gone', 'Lane 4')];
  expect(dossierBlocks([heading(1), heading(4), { type: 'callout', content }], fileOf)).toEqual([
    heading(4),
    heading(6),
    {
      type: 'callout',
      content: [
        heading(6),
        { type: 'bookmarkCard', attrs: { title: 'a.png', url: '/a' } },
        { type: 'bookmarkCard', attrs: { title: 'Lane 3', url: '/b' } },
        { type: 'paragraph', content: [{ type: 'text', text: 'gone.png' }] },
      ],
    },
  ]);
});

it.each(['=1+1', '+82 10-1234', '-x', '@SUM(A1)', '\t=1', '\r=1', '  =HYPERLINK("x")', '\n@x'])(
  'keeps a spreadsheet from running %j',
  (title) => {
    const attack = entry({ title, tags: named('=a', 'b,"c"'), references: named(title) });
    const cell = `"'${title.replaceAll('"', '""')}"`;
    expect(csvText(dossierRows([attack], ['ID', 'Date']))).toBe(
      `${CSV_BOM}"ID","Date"\r\n"e1","2026-12-01 09:30",${cell},0,"'=a; b,""c""",${cell},"2026-12-02 10:00"\r\n`,
    );
  },
);
