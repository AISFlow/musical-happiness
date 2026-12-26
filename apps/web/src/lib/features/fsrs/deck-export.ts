/** The cards shown of a deck as a Markdown file, in the reader's language. */
import { m } from '$lib/i18n/paraglide/messages.js';
import { deckMarkdown, type Detail, type ExportedCard } from '$lib/logic/fsrs-export.ts';
import type { DeckFilter } from '$lib/logic/fsrs-deck-filter.ts';
import type { FsrsCardView } from '$lib/state/fsrs-types.ts';

import { cardKindLabel, cardStateLabel, deckFilterLabel, sourceKindLabel } from './fsrs-labels.ts';

export interface ShownCards {
  readonly cards: readonly FsrsCardView[];
  readonly filter: DeckFilter;
  readonly search: string;
  /** The day it is written, `YYYY-MM-DD`, where the reader is. */
  readonly day: string;
}

function sourceLine({ source }: FsrsCardView): string {
  if (!source) return '';
  return [
    sourceKindLabel(source.kind),
    source.pageNumber ? m.fsrs_source_page({ page: source.pageNumber }) : '',
    source.sectionAnchor ?? '',
  ]
    .filter((part) => part !== '')
    .join(' · ');
}

const held = (details: readonly Detail[]): Detail[] => details.filter(([, value]) => value !== '');

const exportedCard = (card: FsrsCardView): ExportedCard => ({
  kind: cardKindLabel(card.cardKind),
  cloze: card.cardKind === 'cloze',
  front: card.front,
  back: card.back,
  clozeIndex: card.clozeIndex,
  quote: card.source?.quote,
  details: held([
    [m.fsrs_md_state(), cardStateLabel(card.state)],
    [m.fsrs_md_lapses(), card.lapses > 0 ? String(card.lapses) : ''],
    [m.fsrs_md_tags(), card.tags.join(', ')],
    [m.fsrs_md_source(), sourceLine(card)],
  ]),
});

export function shownCardsMarkdown({ cards, filter, search, day }: ShownCards): string {
  return deckMarkdown({
    title: m.fsrs_deck_title(),
    details: held([
      [m.fsrs_md_cards(), String(cards.length)],
      [m.fsrs_md_filter(), deckFilterLabel(filter)],
      [m.fsrs_md_search(), search.trim()],
      [m.fsrs_md_exported(), day],
    ]),
    cards: cards.map(exportedCard),
    words: {
      question: m.fsrs_md_question(),
      answer: m.fsrs_md_answer(),
      notes: m.fsrs_md_notes(),
      quote: m.fsrs_md_quote(),
    },
  });
}
