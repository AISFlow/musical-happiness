/** What a journal's entries are found by: the tags and references read in a text, and the filter. */
import { describe, expect, it } from 'vitest';

import type { BodyNode } from '$lib/logic/body-nodes.ts';
import {
  filterEntries,
  indexEntry,
  mentionsIn,
  mentionsInText,
  narrowedFacets,
  rankedFacets,
  type EntryFilter,
} from '$lib/logic/journal-index.ts';

const text = (value: string, ...marks: string[]): BodyNode => ({
  type: 'text',
  text: value,
  marks: marks.map((type) => ({ type })),
});
const line = (...content: BodyNode[]): BodyNode => ({ type: 'paragraph', content });

describe('mentionsInText', () => {
  it.each<[string, string, string[], string[]?]>([
    ['tags of any script, folded', '#PCR and #실험_1, #lab/gel.', ['pcr', '실험_1', 'lab/gel']],
    ['a number or a heading is no tag', '#12 # Title ##x a#b &#39; \\#no', []],
    ['a tag longer than an entry takes', `#${'a'.repeat(41)}`, []],
    ['a code span, and one never closed', '`#a` ``#b ` #c`` `#d', ['d']],
    ['code spans by the length of their marks', '``#a`#b``#c ```#d``#e`#f', ['c', 'd', 'e', 'f']],
    ['a fenced block', '#a\n```sh\n#b [[B]]\n```\n#c\n~~~\n#d', ['a', 'c']],
    ['a code span of three backticks opens no block', '```#a```\n#b', ['b']],
    ['addresses', 'https://x.org/p?q=#frag [see](#results) #real', ['real']],
    ['titles in an address or a link', 'https://x.org/[[C]] [y](a/[[C]]) [[D]]', [], ['D']],
    ['an address in a title', '[[See https://x.org/a]] #b', ['b'], ['See https://x.org/a']],
    ['an address or a link in angle brackets', '[a](<b c #no>) <https://x.org/#no>#yes', ['yes']],
    ['a link to a heading of its own text', '[[#Results]] ![[#Notes]] #x', ['x']],
    ['links by title', '[[Protocol A#Step 2|step]] ![[Embed]] #x', ['x'], ['Protocol A']],
  ])('%s', (_, written, tags, titles = []) => {
    expect(mentionsInText(written)).toEqual({ tags, titles });
  });

  it('reads a text of many backticks at once', () => {
    const start = performance.now();
    mentionsInText(`#a ${'`x'.repeat(60_000)}`);
    expect(performance.now() - start).toBeLessThan(1000);
  });
});

it('reads a text that names the same many times over, each once', () => {
  const again = '#x [[Y]] '.repeat(150_000);
  expect(mentionsIn([line(text(again)), line(text(again))])).toEqual({
    tags: ['x'],
    titles: ['Y'],
    ids: [],
  });
});

it('reads a body through its marks and its blocks, and no code, link or suggestion', () => {
  const found = mentionsIn([
    line(text('#p'), text('cr', 'bold'), text(' #code', 'code'), text(' #link', 'link')),
    line(text('#maybe', 'suggestionInsert'), { type: 'reference', attrs: { id: 'r1' } }),
    { type: 'codeBlock', content: [text('#define X [[Y]]')] },
    { type: 'bulletList', content: [{ type: 'listItem', content: [line(text('[[Gel run]]'))] }] },
    { type: 'transclusion', attrs: { id: 't1', heading: '' } },
  ]);
  expect(found).toEqual({ tags: ['pcr'], titles: ['Gel run'], ids: ['r1', 't1'] });
});

const entry = (
  title: string,
  tags: string[],
  sealCount: number,
  body: string,
  ids: string[] = [],
) =>
  indexEntry(
    { title, tags, sealCount, previewText: body },
    { ...mentionsInText(body), ids },
    (id) => (id === 'seen' ? 'Protocol A' : undefined),
  );
const ENTRIES = [
  entry('Gel run', ['pcr'], 2, 'Bands at 300 bp #PCR #gel', ['seen']),
  entry('Primer order', ['orders'], 0, 'See [[protocol a]] and #gel'),
  entry('카페 메모', [], 1, 'nothing', ['hidden']),
];
const ALL: EntryFilter = { query: '', sealed: false, tags: [], references: [] };
const named = (key: string) => ({ key, label: key });

it('joins the tags on an entry with those in its text, and references by title', () => {
  const [first, second, third] = ENTRIES;
  expect(first?.tags.map(({ key }) => key)).toEqual(['pcr', 'gel']);
  expect(first?.references).toEqual([{ key: 'protocol a', label: 'Protocol A' }]);
  expect(second?.references[0]?.key).toBe('protocol a');
  expect(third?.references).toEqual([]);
});

it.each<[string, Partial<EntryFilter>, string[]]>([
  ['nothing asked', {}, ['Gel run', 'Primer order', '카페 메모']],
  ['every word, in any case', { query: ' BP  gel ' }, ['Gel run']],
  ['a tag typed', { query: '#orders' }, ['Primer order']],
  ['letters apart or together', { query: '카페'.normalize('NFD') }, ['카페 메모']],
  ['sealed entries only', { sealed: true }, ['Gel run', '카페 메모']],
  ['every tag picked', { tags: [named('gel'), named('pcr')] }, ['Gel run']],
  ['a reference', { references: [named('protocol a')] }, ['Gel run', 'Primer order']],
  ['all of them together', { sealed: true, tags: [named('orders')] }, []],
])('leaves the entries that answer %s', (_, asked, titles) => {
  const left = filterEntries(ENTRIES, { ...ALL, ...asked });
  expect(left.map((one) => one.entry.title)).toEqual(titles);
});

it('keeps the order of the chips when a filter narrows them, and those picked', () => {
  const tags = ENTRIES.map((one) => one.tags);
  const ranked = rankedFacets(tags);
  expect(ranked.map(({ key, count }) => [key, count])).toEqual([
    ['gel', 2],
    ['orders', 1],
    ['pcr', 1],
  ]);
  const narrowed = narrowedFacets(ranked, tags.slice(1), [named('pcr'), named('gone')]);
  expect(narrowed.map(({ key, count }) => [key, count])).toEqual([
    ['gel', 1],
    ['orders', 1],
    ['pcr', 0],
    ['gone', 0],
  ]);
});
