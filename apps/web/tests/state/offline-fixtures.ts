/** What the tests of the offline copies keep: a page, an article and flashcards. */
import type { FsrsCardList, FsrsCardView } from '$lib/state/fsrs-types.ts';
import type { ReaderItemDetail } from '$lib/state/reader-types.ts';

import { item } from '../ui/reader/reader-fixtures.ts';

export const NOW = 1_700_000_000_000;
const DAY = 24 * 60 * 60;
const due = (intervalSeconds: number) => ({ intervalSeconds });

export function flashcard(id: string, change: Partial<FsrsCardView> = {}): FsrsCardView {
  return {
    id,
    workspaceId: 'team',
    state: 'review',
    stability: 4,
    difficulty: 5,
    reps: 3,
    lapses: 0,
    dueAt: NOW - 1000,
    lastReviewAt: NOW - 4 * DAY * 1000,
    nextIntervals: { again: due(600), hard: due(DAY), good: due(2 * DAY), easy: due(9 * DAY) },
    ...change,
  } as FsrsCardView;
}

export const deckOf = (cards: FsrsCardView[]): FsrsCardList => ({
  cards,
  dueCount: cards.length,
  totalCount: cards.length,
  canUseFsrs: true,
});

export const article = (id: string, isRead = false): ReaderItemDetail => ({
  item: item(id, { workspaceId: 'team', isRead }),
  contentMarkdown: `text of ${id}`,
  highlights: [],
});
