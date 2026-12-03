/**
 * Lazy-loaded CSV and iCalendar menu actions for `ViewHeader.svelte`, and
 * the line that opens the spreadsheet import beside them:
 * snapshots `board`, `view`, and `cards()` synchronously when clicked so
 * switching views or filters while the export module downloads never exports
 * another view's cards, and reports chunk load failures to the workspace.
 */
import CalendarPlusIcon from '@lucide/svelte/icons/calendar-plus';
import FileInputIcon from '@lucide/svelte/icons/file-input';
import FileSpreadsheetIcon from '@lucide/svelte/icons/file-spreadsheet';
import GraduationCapIcon from '@lucide/svelte/icons/graduation-cap';

import { loadModule } from '$lib/chunk-reload.svelte.ts';
import type { MenuAction } from '$lib/components/menu/actions.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { displayProperty } from '$lib/logic/calendar.ts';
import { isRnrBoard } from '$lib/logic/rnr-schema.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/index.ts';

export interface ViewExportLoaders {
  csv?: () => Promise<{
    saveViewCsv: (board: BoardStore, view: BoardView, cards: readonly Card[]) => Promise<void>;
  }>;
  ics?: () => Promise<{
    saveViewIcs: (
      board: BoardStore,
      view: BoardView,
      cards: readonly Card[],
      cardHref: (cardId: string) => string,
    ) => void;
  }>;
}

/** Whether the view has a property to put its cards on days by. */
export function canSaveViewIcs(board: BoardStore, view: BoardView): boolean {
  return displayProperty(view.fields.dateProperty, board.board?.cardProperties ?? []) !== undefined;
}

/**
 * "Import spreadsheet…", beside the export, for an editor of the board, where
 * the page offers it (`open`; a public link does not).
 */
export function importSpreadsheetActions(
  board: BoardStore,
  separated: boolean,
  open: (() => void) | undefined,
): MenuAction[] {
  if (!open || !board.canEdit) return [];
  return [
    {
      id: 'import-spreadsheet',
      label: m.board_import_open(),
      icon: FileInputIcon,
      separated,
      run: open,
    },
  ];
}

/**
 * "R&R studio", where the page offers it (`open`; a public link does not):
 * for an editor of any board (who can add a letter's items to it), and for
 * a reader of a board that already holds R&R items (who can follow them and
 * compile the response letter).
 */
export function rnrStudioActions(
  board: BoardStore,
  separated: boolean,
  open: (() => void) | undefined,
): MenuAction[] {
  if (!open || !(board.canEdit || isRnrBoard(board.board?.cardProperties ?? []))) return [];
  return [
    { id: 'rnr-studio', label: m.view_rnr_studio(), icon: GraduationCapIcon, separated, run: open },
  ];
}

/** Builds the CSV (and, when dated, iCalendar) export menu items for a view. */
export function viewExportActions(
  board: BoardStore,
  view: BoardView,
  exportCards: (() => readonly Card[]) | undefined,
  cardHref: ((cardId: string) => string) | undefined,
  separated: boolean,
  loaders?: ViewExportLoaders,
): MenuAction[] {
  if (!exportCards) return [];
  const loadCsv = loaders?.csv ?? (() => import('./view-csv.ts'));
  const loadIcs = loaders?.ics ?? (() => import('./view-ics.ts'));
  const save: MenuAction = {
    id: 'export-csv',
    label: m['ViewHeader.export-csv'](),
    icon: FileSpreadsheetIcon,
    separated,
    run: () => {
      const [currentBoard, currentView, snapshotCards] = [board, view, exportCards()];
      void loadModule(loadCsv, (error) => {
        currentBoard.workspace.report('load', error);
      }).then((mod) => mod?.saveViewCsv(currentBoard, currentView, snapshotCards));
    },
  };
  if (!cardHref || !canSaveViewIcs(board, view)) return [save];
  const href = cardHref;
  const calendar: MenuAction = {
    id: 'export-ics',
    label: m.view_export_ics(),
    icon: CalendarPlusIcon,
    run: () => {
      const [currentBoard, currentView, snapshotCards] = [board, view, exportCards()];
      const urls = new Map(snapshotCards.map((card) => [card.id, href(card.id)]));
      void loadModule(loadIcs, (error) => {
        currentBoard.workspace.report('load', error);
      }).then((mod) => {
        mod?.saveViewIcs(currentBoard, currentView, snapshotCards, (id) => urls.get(id) ?? '');
      });
    },
  };
  return [save, calendar];
}
