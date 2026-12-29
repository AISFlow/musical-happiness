/** The leeches and the tags of a deck, and the cards a tag leaves. */
import { describe, expect, it } from 'vitest';

import { filterDeck, leechesOf, topTags } from '$lib/logic/fsrs-deck-filter.ts';

const card = (front: string, tags: string[], lapses = 0, difficulty = 5) => ({
  front,
  back: '',
  tags,
  state: 'review',
  lapses,
  difficulty,
});

describe('the tags of a deck', () => {
  it('offers the eight most cards have, those used alike by name', () => {
    const cards = [
      card('a', ['zeta', 'geo', 'rust']),
      card('b', ['geo', 'rust']),
      card('c', ['geo', 'h', 'g', 'f', 'e', 'd', 'c', 'b']),
    ];
    const tags = topTags(cards);
    expect(tags.slice(0, 3)).toEqual([
      { tag: 'geo', count: 3 },
      { tag: 'rust', count: 2 },
      { tag: 'b', count: 1 },
    ]);
    expect(tags.map(({ tag }) => tag)).toEqual(['geo', 'rust', 'b', 'c', 'd', 'e', 'f', 'g']);
    expect(topTags(cards, 'zeta').at(-1)).toEqual({ tag: 'zeta', count: 1 });
    expect(topTags([], 'gone')).toEqual([{ tag: 'gone', count: 0 }]);
    expect(topTags([card('a', ['twice', 'twice'])])).toEqual([{ tag: 'twice', count: 1 }]);
  });

  it('leaves the cards of the tag itself, not of one like it, and still searches them', () => {
    const cards = [card('Vienna', ['geo']), card('Danube', ['geo']), card('Vienna', ['geology'])];
    expect(filterDeck(cards, 'all', '', 'geo')).toEqual(cards.slice(0, 2));
    expect(filterDeck(cards, 'all', 'vienna', 'geo')).toEqual([cards[0]]);
    expect(filterDeck(cards, 'new', '', 'geo')).toEqual([]);
  });
});

it('lists the leeches from the most forgotten, the harder first', () => {
  const cards = [card('a', [], 2, 6), card('b', [], 1, 10), card('c', [], 4), card('d', [], 2, 9)];
  expect(leechesOf(cards).map(({ front }) => front)).toEqual(['c', 'd', 'a']);
});
