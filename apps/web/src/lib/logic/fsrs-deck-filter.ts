/**
 * Which cards of a flashcard deck are shown: those of a filter that have the tag picked and
 * hold the words searched for; and the tags there are to pick.
 */
import { foldCase } from './text.ts';

/** `due` is the server's to tell; the others are read off the cards. */
export const DECK_FILTERS = ['all', 'due', 'hard', 'new'] as const;
export type DeckFilter = (typeof DECK_FILTERS)[number];

/** Forgotten this often in review, a card is a leech: it takes time and does not stay. */
export const LEECH_LAPSES = 2;
/**
 * The difficulty (1 to 10, 0 before the first review) a card is hard from. FSRS starts a
 * card at 7.2 at the most, so one bad answer alone does not make a card hard.
 */
export const HARD_DIFFICULTY = 8;

export interface FilteredCard {
  readonly front: string;
  readonly back: string;
  readonly tags: readonly string[];
  readonly state: string;
  readonly lapses: number;
  readonly difficulty: number;
}

export const isLeech = (card: Pick<FilteredCard, 'lapses'>): boolean => card.lapses >= LEECH_LAPSES;

const isHard = (card: FilteredCard): boolean => isLeech(card) || card.difficulty >= HARD_DIFFICULTY;

/** The leeches of a deck, the most forgotten first, and of those the hardest. */
export function leechesOf<Card extends FilteredCard>(cards: readonly Card[]): Card[] {
  return cards.filter(isLeech).sort((a, b) => b.lapses - a.lapses || b.difficulty - a.difficulty);
}

/** The tags offered beside the filters. */
export const TOP_TAGS = 8;

export interface TagCount {
  readonly tag: string;
  readonly count: number;
}

/**
 * The tags most cards have, the most used first and those used alike by name. `picked` is
 * always among them, however few cards have it: it can only be let go of where it is shown.
 */
export function topTags(cards: readonly Pick<FilteredCard, 'tags'>[], picked?: string): TagCount[] {
  const counts = new Map<string, number>(picked === undefined ? [] : [[picked, 0]]);
  // A card imported with a tag twice is one card of it.
  const tags = cards.flatMap((card) => [...new Set(card.tags)]);
  for (const tag of tags) counts.set(tag, (counts.get(tag) ?? 0) + 1);
  const all = Array.from(counts, ([tag, count]) => ({ tag, count })).sort(
    (a, b) => b.count - a.count || a.tag.localeCompare(b.tag),
  );
  return all.filter(({ tag }, at) => at < TOP_TAGS || tag === picked);
}

/**
 * The cards of `filter` with the tag `tag`, where one is picked, whose front, back and tags
 * hold every word of `search`, in their order.
 */
export function filterDeck<Card extends FilteredCard>(
  cards: readonly Card[],
  filter: DeckFilter,
  search: string,
  tag?: string,
): Card[] {
  const words = foldCase(search).split(/\s+/).filter(Boolean);
  return cards.filter((card) => {
    if (tag !== undefined && !card.tags.includes(tag)) return false;
    if (filter === 'hard' && !isHard(card)) return false;
    if (filter === 'new' && card.state !== 'new') return false;
    if (words.length === 0) return true;
    const text = foldCase([card.front, card.back, ...card.tags].join('\n'));
    return words.every((word) => text.includes(word));
  });
}
