/**
 * What the boxes of a wiki narrow by (logic/wiki-text-match.ts), its tree
 * narrowed so (wiki-tree-filter.ts), and the pages around one
 * (wiki-neighbors.ts).
 */
import { describe, expect, it } from 'vitest';

import { pageTree, type PlacedPage } from '$lib/logic/page-tree.ts';
import { neighborsOf } from '$lib/logic/wiki-neighbors.ts';
import { hasText, matchParts } from '$lib/logic/wiki-text-match.ts';
import { filterTree } from '$lib/logic/wiki-tree-filter.ts';

interface Page extends PlacedPage {
  title: string;
}
const page = (id: string, title: string, parentId = ''): Page => ({
  id,
  title,
  parentId,
  order: id,
});
const TREE = pageTree([
  page('a', 'Handbook'),
  page('b', 'Travel', 'a'),
  page('c', 'Trains', 'b'),
  page('d', 'Holidays', 'a'),
  page('e', 'Minutes'),
  page('f', 'Travel log'),
]);

/** Each piece of the text, what was looked for in brackets. */
const marked = (text: string, query: string): string =>
  matchParts(text, query)
    .map((part) => (part.matched ? `[${part.text}]` : part.text))
    .join('');

describe('what was looked for in a text', () => {
  it('is each place of it, of either case', () => {
    expect(marked('Plan the plan', 'PLAN')).toBe('[Plan] the [plan]');
    expect(marked('aaaa', 'aa')).toBe('[aa][aa]');
    expect(marked('Plan', '  ')).toBe('Plan');
    expect(marked('Plan', 'x')).toBe('Plan');
    expect(matchParts('', 'x')).toEqual([]);
  });

  it('is found however the letters are composed', () => {
    const decomposed = '도로 계획'.normalize('NFD');
    expect(marked(decomposed, '계획')).toBe('도로 [계획]');
    expect(hasText('도로 계획', '계획'.normalize('NFD'))).toBe(true);
  });

  it('is marked where it is after a letter that is longer without its case', () => {
    expect(marked('İstanbul plan', 'plan')).toBe('İstanbul [plan]');
    expect(marked('İi', 'i')).toBe('[İ][i]');
  });

  it('is text, whatever it looks like', () => {
    expect(marked('<b>.*</b>', '.*')).toBe('<b>[.*]</b>');
  });

  it('gives each piece its own place', () => {
    const places = matchParts('a b a b', 'a').map((part) => part.at);
    expect(new Set(places).size).toBe(places.length);
  });
});

describe('the tree narrowed', () => {
  it('has the pages found and those above them, where they are in the whole tree', () => {
    const { rows, matches } = filterTree(TREE, 'trai', (each) => each.title);
    expect([...matches]).toEqual(['c']);
    expect(rows.map((row) => [row.page.id, row.depth, row.position, row.siblings])).toEqual([
      ['a', 0, 1, 3],
      ['b', 1, 1, 2],
      ['c', 2, 1, 1],
    ]);
    expect(rows.every((row) => !row.hasChildren)).toBe(true);
  });

  it('counts a page above that is found too, and is empty where none is', () => {
    const { rows, matches } = filterTree(TREE, 'travel', (each) => each.title);
    expect([...matches]).toEqual(['b', 'f']);
    expect(rows.map((row) => row.page.id)).toEqual(['a', 'b', 'f']);
    expect(filterTree(TREE, 'zebra', (each) => each.title).rows).toEqual([]);
  });
});

describe('the pages around one', () => {
  const ids = (pages: readonly Page[] | undefined) => pages?.map((each) => each.id);

  it('are those above it, the topmost first, and those of the same parent in order', () => {
    const at = neighborsOf(TREE, 'c');
    expect([ids(at?.above), ids(at?.siblings), at?.at]).toEqual([['a', 'b'], ['c'], 0]);
    const beside = neighborsOf(TREE, 'd');
    expect([ids(beside?.above), ids(beside?.siblings), beside?.at]).toEqual([['a'], ['b', 'd'], 1]);
  });

  it('are the pages at the top for one at the top, and none for a page not there', () => {
    expect(ids(neighborsOf(TREE, 'e')?.siblings)).toEqual(['a', 'e', 'f']);
    expect(neighborsOf(TREE, 'gone')).toBeUndefined();
  });
});
