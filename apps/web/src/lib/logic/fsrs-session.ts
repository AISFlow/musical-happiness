/**
 * What a session of flashcards came to: how the answers were rated, how many were
 * recalled, and how long one took. A card rated `again` comes back in the session, so a
 * card can be answered more than once, and each answer counts.
 */

/** The ratings, the worst first, as the buttons and the distribution show them. */
export const SESSION_RATINGS = ['again', 'hard', 'good', 'easy'] as const;
export type SessionRating = (typeof SESSION_RATINGS)[number];

/** The most time one answer counts for: a session left open does not make a card slow. */
export const ANSWER_MS_MAX = 5 * 60_000;

export interface SessionAnswer<Card extends { readonly id: string }> {
  /** The card as the answer left it. */
  readonly card: Card;
  readonly rating: SessionRating;
  /** From the card being shown to its rating, on a clock that never goes back. */
  readonly ms: number;
}

export interface SessionStats {
  readonly total: number;
  readonly counts: Readonly<Record<SessionRating, number>>;
  /** The answers not rated `again`. */
  readonly passed: number;
  /** `passed` of `total`, 0 to 1; 0 of no answers, and never what rounds to 100% with one missed. */
  readonly passRate: number;
  readonly totalMs: number;
  readonly averageMs: number;
}

export function sessionStats(
  answers: readonly Pick<SessionAnswer<{ readonly id: string }>, 'rating' | 'ms'>[],
): SessionStats {
  const counts = { again: 0, hard: 0, good: 0, easy: 0 };
  let totalMs = 0;
  for (const { rating, ms } of answers) {
    counts[rating] += 1;
    totalMs += Math.min(Math.max(0, ms), ANSWER_MS_MAX);
  }
  const total = answers.length;
  const passed = total - counts.again;
  return {
    total,
    counts,
    passed,
    passRate: total === 0 ? 0 : Math.min(passed / total, counts.again > 0 ? 0.99 : 1),
    totalMs,
    averageMs: total === 0 ? 0 : totalMs / total,
  };
}

/** The cards rated `again` at least once, each once and as its last answer left it, in the order they were first missed. */
export function missedCards<Card extends { readonly id: string }>(
  answers: readonly SessionAnswer<Card>[],
): Card[] {
  const latest = new Map(answers.map(({ card }) => [card.id, card]));
  const missed = new Set(
    answers.filter(({ rating }) => rating === 'again').map(({ card }) => card.id),
  );
  return [...missed].flatMap((id) => latest.get(id) ?? []);
}

/** `ms` as `m:ss`, or `h:mm:ss` from an hour on. */
export function clockTime(ms: number): string {
  const seconds = Math.round(ms / 1000);
  const two = (value: number): string => String(value).padStart(2, '0');
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);
  return hours > 0
    ? `${hours}:${two(minutes % 60)}:${two(seconds % 60)}`
    : `${minutes}:${two(seconds % 60)}`;
}
