/** Localized labels for FSRS card kinds, states, ratings, filters, and source anchor kinds. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { DeckFilter } from '$lib/logic/fsrs-deck-filter.ts';
import type { SessionRating } from '$lib/logic/fsrs-session.ts';
import type { FsrsCardKind, FsrsSourceKind, FsrsState } from '$lib/state/fsrs-types.ts';

export function cardKindLabel(kind: FsrsCardKind): string {
  return kind === 'cloze' ? m.fsrs_kind_cloze() : m.fsrs_kind_qa();
}

export function cardStateLabel(state: FsrsState): string {
  switch (state) {
    case 'new':
      return m.fsrs_state_new();
    case 'learning':
      return m.fsrs_state_learning();
    case 'review':
      return m.fsrs_state_review();
    case 'relearning':
      return m.fsrs_state_relearning();
  }
}

export function sourceKindLabel(kind: FsrsSourceKind): string {
  switch (kind) {
    case 'wiki':
      return m.fsrs_source_kind_wiki();
    case 'card':
      return m.fsrs_source_kind_card();
    case 'unit':
      return m.fsrs_source_kind_unit();
    case 'file':
      return m.fsrs_source_kind_file();
    case 'paper':
      return m.fsrs_source_kind_paper();
    case 'reader':
      return m.fsrs_source_kind_reader();
  }
}

export function ratingLabel(rating: SessionRating): string {
  switch (rating) {
    case 'again':
      return m.fsrs_rate_again();
    case 'hard':
      return m.fsrs_rate_hard();
    case 'good':
      return m.fsrs_rate_good();
    case 'easy':
      return m.fsrs_rate_easy();
  }
}

export function deckFilterLabel(filter: DeckFilter): string {
  switch (filter) {
    case 'all':
      return m.fsrs_filter_all();
    case 'due':
      return m.fsrs_filter_due();
    case 'hard':
      return m.fsrs_filter_hard();
    case 'new':
      return m.fsrs_state_new();
  }
}
