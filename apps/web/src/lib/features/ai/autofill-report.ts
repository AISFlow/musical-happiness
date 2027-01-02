/**
 * What a run of the autofill did (`BoardAiAutofillDialog.svelte`), in words: each card it was
 * asked for and what became of it, as the server answered, or, where the reader stopped the
 * run, as the board shows it.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { BoardAiAutofillItem, BoardAiAutofillResult } from '$lib/state/assistant.ts';
import { autofillWrittenSince } from '$lib/state/board-autofill.svelte.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

/** What a run asked: its cards, its property, and what they held when it began. */
export interface Asked {
  cardIds: readonly string[];
  propertyId: string;
  before: Readonly<Record<string, string>>;
}

export interface Report {
  testId: string;
  summary: string;
  rows: { cardId: string; status: string; text: string }[];
}

function reasonLabel(item: BoardAiAutofillItem): string {
  switch (item.reason) {
    case 'empty_card':
      return m.ai_autofill_reason_empty_card();
    case 'no_matching_options':
      return m.ai_autofill_reason_no_matching_options();
    case 'empty_result':
      return m.ai_autofill_reason_empty_result();
    case 'too_long':
      return m.ai_autofill_reason_too_long();
    case 'changed':
      return m.ai_autofill_reason_changed();
    case 'card_deleted':
      return m.ai_autofill_reason_card_deleted();
    case 'timed_out':
      return m.ai_autofill_reason_timed_out();
    case 'invalid_value':
      return m.ai_autofill_reason_invalid_value();
    case 'ai_rate_limited':
      return m.ai_refused_rate_limited();
    case 'ai_refused':
      return m.ai_refused_refused();
    case 'ai_unavailable':
      return m.ai_refused_unavailable();
    case 'ai_not_configured':
      return m.ai_refused_not_configured();
    case 'ai_key_unreadable':
      return m.ai_refused_key_unreadable();
    case 'ai_disabled':
      return m.ai_refused_disabled();
    case undefined:
      return '';
    default:
      return m.ai_autofill_reason_failed();
  }
}

function summaryText(answered: BoardAiAutofillResult): string {
  let updated = 0;
  let skipped = 0;
  let failed = 0;
  for (const item of answered.items) {
    if (item.status === 'updated') updated += 1;
    else if (item.status === 'skipped') skipped += 1;
    else failed += 1;
  }
  if (skipped === 0 && failed === 0) return m.ai_autofill_done({ updated });
  return m.ai_autofill_done_partial({ updated, skipped, failed });
}

function statusText(item: BoardAiAutofillItem): string {
  const reason = item.reason ? ` · ${reasonLabel(item)}` : '';
  if (item.status === 'updated') return m.ai_autofill_status_updated();
  if (item.status === 'skipped') return `${m.ai_autofill_status_skipped()}${reason}`;
  return `${m.ai_autofill_status_failed()}${reason}`;
}

/** The report of a run that was answered. */
export function answeredReport(result: BoardAiAutofillResult): Report {
  const rows = result.items.map((item) => ({
    cardId: item.cardId,
    status: item.status,
    text: statusText(item),
  }));
  return { testId: 'ai-autofill-result', summary: summaryText(result), rows };
}

/** The report of a run that was stopped: what of it the board shows was written. */
export function stoppedReport(board: BoardStore, stopped: Asked): Report {
  const { cardIds: ids, propertyId: id, before } = stopped;
  const cards = autofillWrittenSince(board, ids, id, before);
  const written = cards.filter((card) => card.written).length;
  const unwritten = cards.length - written;
  const rows = cards.map((card) => ({
    cardId: card.cardId,
    status: card.written ? 'updated' : 'not_written',
    text: card.written ? m.ai_autofill_status_updated() : m.ai_autofill_status_not_written(),
  }));
  const summary =
    written === 0
      ? m.ai_autofill_stopped_none()
      : m.ai_autofill_stopped_partial({ written, unwritten });
  return { testId: 'ai-autofill-stopped', summary, rows };
}
