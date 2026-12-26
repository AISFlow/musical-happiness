/** Which cards of a flashcard deck are shown: those of a filter that hold the words searched for. */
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

/** The cards of `filter` whose front, back and tags hold every word of `search`, in their order. */
export function filterDeck<Card extends FilteredCard>(
  cards: readonly Card[],
  filter: DeckFilter,
  search: string,
): Card[] {
  const words = foldCase(search).split(/\s+/).filter(Boolean);
  return cards.filter((card) => {
    if (filter === 'hard' && !isHard(card)) return false;
    if (filter === 'new' && card.state !== 'new') return false;
    if (words.length === 0) return true;
    const text = foldCase([card.front, card.back, ...card.tags].join('\n'));
    return words.every((word) => text.includes(word));
  });
}
