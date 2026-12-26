/** What a session of flashcards came to, and which cards of a deck a filter leaves. */
import { describe, expect, it } from 'vitest';

import { filterDeck, type FilteredCard } from '$lib/logic/fsrs-deck-filter.ts';
import {
  ANSWER_MS_MAX,
  clockTime,
  missedCards,
  sessionStats,
  type SessionRating,
} from '$lib/logic/fsrs-session.ts';

const answer = (id: string, rating: SessionRating, ms = 1000, reps = 1) => ({
  card: { id, reps },
  rating,
  ms,
});

describe('the figures of a session', () => {
  it('count every answer, those not rated again as passed', () => {
    const stats = sessionStats([
      answer('a', 'again', 9000),
      answer('b', 'hard', 5000),
      answer('c', 'easy', 2000),
      answer('a', 'good', 4000),
    ]);
    expect(stats).toEqual({
      total: 4,
      counts: { again: 1, hard: 1, good: 1, easy: 1 },
      passed: 3,
      passRate: 0.75,
      totalMs: 20_000,
      averageMs: 5000,
    });
  });

  it('are zero of no answers, and an answer left open counts for five minutes at most', () => {
    expect(sessionStats([])).toMatchObject({ total: 0, passRate: 0, averageMs: 0 });
    expect(sessionStats([answer('a', 'good', 3_600_000)]).totalMs).toBe(ANSWER_MS_MAX);
  });

  it('never read as all recalled where one was missed', () => {
    const answered = (good: number, again: number) =>
      sessionStats([
        ...Array.from({ length: good }, () => ({ rating: 'good' as const, ms: 0 })),
        ...Array.from({ length: again }, () => ({ rating: 'again' as const, ms: 0 })),
      ]);
    const shown = new Intl.NumberFormat('en', { style: 'percent' });
    expect(shown.format(answered(299, 1).passRate)).toBe('99%');
    expect(shown.format(answered(300, 0).passRate)).toBe('100%');
    expect(shown.format(answered(2, 1).passRate)).toBe('67%');
  });

  it('name each missed card once, as its last answer left it', () => {
    const missed = missedCards([
      answer('a', 'again', 1, 1),
      answer('b', 'good', 1, 1),
      answer('c', 'again', 1, 1),
      answer('a', 'again', 1, 2),
      answer('a', 'good', 1, 3),
    ]);
    expect(missed).toEqual([
      { id: 'a', reps: 3 },
      { id: 'c', reps: 1 },
    ]);
  });

  it('tell the time in minutes, and in hours from an hour on', () => {
    expect([0, 9_600, 65_000, 3_725_000].map(clockTime)).toEqual([
      '0:00',
      '0:10',
      '1:05',
      '1:02:05',
    ]);
  });
});

describe('the filters of a deck', () => {
  const card = (front: string, over: Partial<FilteredCard> = {}): FilteredCard => ({
    front,
    back: '',
    tags: [],
    state: 'review',
    lapses: 0,
    difficulty: 5,
    ...over,
  });
  const deck = [
    card('Fresh', { state: 'new', difficulty: 0 }),
    card('Lapsed once', { lapses: 1 }),
    card('Leech', { lapses: 2 }),
    card('Difficult', { difficulty: 8, back: 'RefCell 가변성', tags: ['Rust'] }),
  ];
  const shown = (filter: Parameters<typeof filterDeck>[1], search = '') =>
    filterDeck(deck, filter, search).map((each) => each.front);

  it('leave the leeches and the difficult cards, or the new ones', () => {
    expect(shown('hard')).toEqual(['Leech', 'Difficult']);
    expect(shown('new')).toEqual(['Fresh']);
    expect(shown('all')).toHaveLength(4);
    expect(shown('due')).toHaveLength(4);
  });

  it('find every word of a search in the front, the back or a tag, whatever its case', () => {
    expect(shown('all', '  rust REFCELL ')).toEqual(['Difficult']);
    expect(shown('all', '가변성'.normalize('NFD'))).toEqual(['Difficult']);
    expect(shown('all', 'rust fresh')).toEqual([]);
    expect(shown('new', 'leech')).toEqual([]);
  });
});
