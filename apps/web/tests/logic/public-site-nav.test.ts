/**
 * The order the pages of a published site are read in, and the steps from one of them
 * (logic/public-site-nav.ts).
 */
import { describe, expect, it } from 'vitest';

import { pageTree, type PlacedPage } from '$lib/logic/page-tree.ts';
import { readingOrder, stepsFrom } from '$lib/logic/public-site-nav.ts';

const page = (id: string, parentId = '', order = id): PlacedPage => ({ id, parentId, order });
const read = (...pages: PlacedPage[]): string[] =>
  readingOrder(pageTree(pages)).map(({ id }) => id);

describe('the reading order of a site', () => {
  it('is each page, then all below it, whatever order they are listed in', () => {
    const pages = [
      page('c'),
      page('a2x', 'a2'),
      page('b'),
      page('a2', 'a'),
      page('a'),
      page('a1', 'a'),
      page('b1', 'b'),
    ];
    const order = ['a', 'a1', 'a2', 'a2x', 'b', 'b1', 'c'];
    expect(read(...pages)).toEqual(order);
    expect(read(...pages.toReversed())).toEqual(order);
  });

  it('goes by the place of each among its siblings, then by its identifier', () => {
    expect(read(page('x', '', 'b'), page('z', '', 'a'), page('y', '', 'a'))).toEqual([
      'y',
      'z',
      'x',
    ]);
  });

  it('has each page once: one below a page the site does not list, and pages in a ring', () => {
    expect(read(page('b', 'hidden'), page('a'), page('b1', 'b'))).toEqual(['a', 'b', 'b1']);
    expect(read(page('a'), page('r1', 'r2'), page('r2', 'r1'), page('s', 's'))).toEqual([
      'a',
      's',
      'r1',
      'r2',
    ]);
  });
});

describe('the steps from a page', () => {
  const order = readingOrder(pageTree([page('a'), page('a1', 'a'), page('b')]));
  const steps = (id: string | undefined) => {
    const { previous, next } = stepsFrom(order, id);
    return [previous?.id, next?.id];
  };

  it('go down into the first below and up out of the last, and stop at either end', () => {
    expect(steps('a')).toEqual([undefined, 'a1']);
    expect(steps('a1')).toEqual(['a', 'b']);
    expect(steps('b')).toEqual(['a1', undefined]);
  });

  it('are none in a site of one page, from no page, and from one the site does not list', () => {
    expect(stepsFrom([page('only')], 'only')).toEqual({});
    expect(stepsFrom([], 'a')).toEqual({});
    expect(steps(undefined)).toEqual([undefined, undefined]);
    expect(steps('hidden')).toEqual([undefined, undefined]);
  });
});
