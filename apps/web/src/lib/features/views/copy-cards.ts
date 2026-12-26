/**
 * Copies cards of a view as a table to paste elsewhere (logic/table-export.ts),
 * for the bar of a selection (BulkBar.svelte). What writes the table is loaded as it
 * is first asked for, and the clipboard is given its promise within the press.
 */
import { loadModule } from '$lib/chunk-reload.svelte.ts';
import { copyWhenRead } from '$lib/editor/copy-text.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { TableFormat } from '$lib/logic/table-export.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

async function tableOf(
  board: BoardStore,
  view: BoardView,
  cards: readonly Card[],
  format: TableFormat,
): Promise<string> {
  const written = await loadModule(
    () => import('$lib/logic/table-export.ts'),
    (error) => {
      board.workspace.report('load', error);
    },
  );
  if (!written) throw new Error('what writes a table did not load');
  const words = {
    title: m['default-properties.title'](),
    unknownPerson: m['centerPanel.unknown-user'](),
    deletedPerson: m.people_deleted_user(),
  };
  return written.viewTableText(board, view, cards, words, format);
}

/** Fails where the browser lets the page write no clipboard, or the table was not written. */
export function copyCards(
  board: BoardStore,
  view: BoardView,
  cards: readonly Card[],
  format: TableFormat,
): Promise<void> {
  return copyWhenRead(tableOf(board, view, cards, format));
}
