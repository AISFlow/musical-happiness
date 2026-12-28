/**
 * A flashcard reviewed on this device, before the server has the review: due when the
 * server said it would be for that rating, in the state its scheduler would put it in
 * (`crates/model/src/fsrs/engine.rs`). How well it is remembered stays as it was: the
 * server works that out, and its card takes the place of this one once it has the review.
 */
import type { FsrsCardView, FsrsRating, FsrsState, ReviewedFsrsCard } from '../state/fsrs-types.ts';

const DAY = 24 * 60 * 60;

function stateAfter(state: FsrsState, rating: FsrsRating): FsrsState {
  const known = state === 'review' || state === 'relearning';
  if (rating === 'again') return known ? 'relearning' : 'learning';
  return rating === 'hard' && !known ? 'learning' : 'review';
}

export function reviewedHere(
  card: FsrsCardView,
  rating: FsrsRating,
  now: number,
): ReviewedFsrsCard {
  const { intervalSeconds } = card.nextIntervals[rating];
  const elapsedDays =
    card.lastReviewAt === null ? 0 : Math.max(0, now - card.lastReviewAt) / (DAY * 1000);
  const reviewed: FsrsCardView = {
    ...card,
    state: stateAfter(card.state, rating),
    reps: card.reps + 1,
    lapses: card.lapses + (rating === 'again' && card.state === 'review' ? 1 : 0),
    elapsedDays,
    scheduledDays: intervalSeconds / DAY,
    dueAt: now + intervalSeconds * 1000,
    lastReviewAt: now,
    updatedAt: now,
  };
  return {
    card: reviewed,
    log: {
      id: `${card.id}/${reviewed.reps}`,
      cardId: card.id,
      rating,
      stateBefore: card.state,
      stateAfter: reviewed.state,
      stabilityBefore: card.stability,
      stabilityAfter: card.stability,
      difficultyBefore: card.difficulty,
      difficultyAfter: card.difficulty,
      elapsedDays,
      scheduledDays: reviewed.scheduledDays,
      reviewedAt: now,
    },
  };
}
