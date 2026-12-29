/** The cards shown of a deck as a Markdown file or a sheet to print, in the reader's language. */
import { m } from '$lib/i18n/paraglide/messages.js';
import { getLocale } from '$lib/i18n/paraglide/runtime.js';
import { deckMarkdown, type Detail, type ExportedCard } from '$lib/logic/fsrs-export.ts';
import { studySheetHtml, type SheetMode } from '$lib/logic/fsrs-study-sheet.ts';
import type { DeckFilter } from '$lib/logic/fsrs-deck-filter.ts';
import type { FsrsCardView } from '$lib/state/fsrs-types.ts';

import { cardKindLabel, cardStateLabel, deckFilterLabel, sourceLabel } from './fsrs-labels.ts';

export interface ShownCards {
  readonly cards: readonly FsrsCardView[];
  readonly filter: DeckFilter;
  readonly search: string;
  /** The tag picked, if one is. */
  readonly tag: string | undefined;
  /** The day it is written, `YYYY-MM-DD`, where the reader is. */
  readonly day: string;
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
    [m.fsrs_md_source(), card.source ? sourceLabel(card.source) : ''],
  ]),
});

/**
 * What the cards are of a deck. A quiz leaves out the tag and the words they were found by:
 * the answer of one may be among them.
 */
function deckDetails({ cards, filter, search, tag, day }: ShownCards, mode?: SheetMode): Detail[] {
  const foundBy: Detail[] = [
    [m.fsrs_md_tags(), tag ?? ''],
    [m.fsrs_md_search(), search.trim()],
  ];
  return held([
    [m.fsrs_md_cards(), String(cards.length)],
    [m.fsrs_md_filter(), deckFilterLabel(filter)],
    ...(mode === 'quiz' ? [] : foundBy),
    [m.fsrs_md_exported(), day],
  ]);
}

export function shownCardsMarkdown(shown: ShownCards): string {
  return deckMarkdown({
    title: m.fsrs_deck_title(),
    details: deckDetails(shown),
    cards: shown.cards.map(exportedCard),
    words: {
      question: m.fsrs_md_question(),
      answer: m.fsrs_md_answer(),
      notes: m.fsrs_md_notes(),
      quote: m.fsrs_md_quote(),
    },
  });
}

export const sheetTitle = (mode: SheetMode): string =>
  mode === 'study' ? m.fsrs_sheet_study_title() : m.fsrs_sheet_quiz_title();

export function shownCardsSheet(shown: ShownCards, mode: SheetMode): string {
  return studySheetHtml({
    mode,
    title: sheetTitle(mode),
    lang: getLocale(),
    details: deckDetails(shown, mode),
    cards: shown.cards.map(exportedCard),
    words: {
      answer: m.fsrs_md_answer(),
      notes: m.fsrs_md_notes(),
      quote: m.fsrs_md_quote(),
      key: m.fsrs_sheet_key(),
    },
  });
}
