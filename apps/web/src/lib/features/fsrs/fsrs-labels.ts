/** Localized labels for FSRS card kinds, states, and source anchor kinds. */
import { m } from '$lib/i18n/paraglide/messages.js';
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
