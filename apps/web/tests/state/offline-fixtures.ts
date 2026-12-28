/** What the tests of the offline copies keep: flashcards and articles. */
import type { FsrsCardList, FsrsCardView } from '$lib/state/fsrs-types.ts';
import type { ReaderItemDetail } from '$lib/state/reader-types.ts';

import { item } from '../ui/reader/reader-fixtures.ts';

export const NOW = 1_700_000_000_000;
const DAY = 24 * 60 * 60;
const due = (intervalSeconds: number) => ({ intervalSeconds });

const nextIntervals = { again: due(600), hard: due(DAY), good: due(2 * DAY), easy: due(9 * DAY) };
const times = { dueAt: NOW - 1000, lastReviewAt: NOW - 4 * DAY * 1000, nextIntervals };
const memory = { state: 'review', stability: 4, difficulty: 5, reps: 3, lapses: 0 };

export const flashcard = (id: string, change: Partial<FsrsCardView> = {}) =>
  ({ id, workspaceId: 'team', ...memory, ...times, ...change }) as FsrsCardView;

export function deckOf(cards: FsrsCardView[]): FsrsCardList {
  return { cards, dueCount: cards.length, totalCount: cards.length, canUseFsrs: true };
}

export function article(id: string): ReaderItemDetail {
  const unread = item(id, { workspaceId: 'team', isRead: false });
  return { item: unread, contentMarkdown: 'text', highlights: [] };
}
