/**
 * The view shown as a CSV file the reader saves (logic/csv.ts), or as a table
 * they copy (logic/table-export.ts): the cards it shows now, filtered, sorted
 * and searched, with the properties it shows. People are named as the board
 * names them, once all of them are known by name, a related card by its title,
 * a file by its name.
 *
 * Not offered on a public link: its views have their people taken out, and
 * a file of them would say something else than the board does.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { csvBlob, csvText } from '$lib/logic/csv.ts';
import { viewTableText, type TableFormat } from '$lib/logic/table-export.ts';
import { viewRows, type RowWords } from '$lib/logic/view-rows.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import { fileName, saveBlob } from '$lib/save.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { viewTitle } from './texts.ts';

/** The name of the file: the board's title and the view's, with nothing a system refuses. */
export function csvFileName(boardTitle: string, shownTitle: string): string {
  return fileName(`${boardTitle} - ${shownTitle}`, '.csv', 'view');
}

/** The words of the rows of a view, in the reader's language. */
const rowWords = (): RowWords => ({
  title: m['default-properties.title'](),
  unknownPerson: m['centerPanel.unknown-user'](),
  deletedPerson: m.people_deleted_user(),
});

/**
 * Saves the cards of the view, as it shows them, as a CSV file, once the people
 * they name are known by name and the files they name by theirs.
 */
export async function saveViewCsv(
  board: BoardStore,
  view: BoardView,
  cards: readonly Card[],
): Promise<void> {
  const boardTitle = board.board?.title || m['Sidebar.untitled-board']();
  const rows = await viewRows(board, view, cards, rowWords());
  saveBlob(csvBlob(csvText(rows)), csvFileName(boardTitle, viewTitle(view)));
}

/** `cards` with the properties the view shows, as a table to paste elsewhere. */
export function viewTable(
  board: BoardStore,
  view: BoardView,
  cards: readonly Card[],
  format: TableFormat,
): Promise<string> {
  return viewTableText(board, view, cards, rowWords(), format);
}
