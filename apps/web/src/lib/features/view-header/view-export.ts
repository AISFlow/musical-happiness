/**
 * Lazy-loaded CSV and iCalendar menu actions for `ViewHeader.svelte`, the
 * lines that open the spreadsheet import, the R&R studio, the board's
 * insights, its automations, its icon and its cover beside them, and the whole of "…" put
 * together (`viewMenuActions`):
 * snapshots `board`, `view`, and `cards()` synchronously when clicked so
 * switching views or filters while the export module downloads never exports
 * another view's cards, and reports chunk load failures to the workspace.
 */
import CalendarPlusIcon from '@lucide/svelte/icons/calendar-plus';
import ChartPieIcon from '@lucide/svelte/icons/chart-pie';
import CopyIcon from '@lucide/svelte/icons/copy';
import FileInputIcon from '@lucide/svelte/icons/file-input';
import FileSpreadsheetIcon from '@lucide/svelte/icons/file-spreadsheet';
import FileTextIcon from '@lucide/svelte/icons/file-text';
import GraduationCapIcon from '@lucide/svelte/icons/graduation-cap';
import ShuffleIcon from '@lucide/svelte/icons/shuffle';
import SmilePlusIcon from '@lucide/svelte/icons/smile-plus';
import TableIcon from '@lucide/svelte/icons/table-2';
import Trash2Icon from '@lucide/svelte/icons/trash-2';
import ZapIcon from '@lucide/svelte/icons/zap';

import { loadModule } from '$lib/chunk-reload.svelte.ts';
import type { MenuAction } from '$lib/components/menu/actions.ts';
import {
  COVER_LOADING,
  coverMenuActions,
  type CoverMenu,
} from '$lib/components/page-banner/cover-menu.ts';
import { copyWhenRead } from '$lib/editor/copy-text.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { displayProperty } from '$lib/logic/calendar.ts';
import { randomEmoji } from '$lib/logic/random-emoji.ts';
import { isRnrBoard } from '$lib/logic/rnr-schema.ts';
import type { TableFormat } from '$lib/logic/table-export.ts';
import type { CopyStatus } from '$lib/logic/view-copy-status.svelte.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { inRowOrder } from './row-order.ts';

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

/**
 * "Copy as CSV" and "Copy as Markdown table", of a view that is a table: its rows
 * as they are when the line is pressed, on the clipboard, and what came of it said
 * by `status`.
 */
function copyActions(
  board: BoardStore,
  view: BoardView,
  exportCards: () => readonly Card[],
  status: CopyStatus,
): MenuAction[] {
  const copy = (format: TableFormat): void => {
    const cards = inRowOrder(board, view, exportCards());
    const count = cards.length;
    const text = loadModule(
      () => import('./view-csv.ts'),
      (error) => {
        board.workspace.report('load', error);
      },
    ).then((mod) => {
      if (!mod) throw new Error('what writes a table did not load');
      return mod.viewTable(board, view, cards, format);
    });
    void status.copy(text, copyWhenRead, {
      copied: format === 'csv' ? m.table_copied_csv({ count }) : m.table_copied_markdown({ count }),
      refused: m.table_copy_refused(),
    });
  };
  return [
    {
      id: 'copy-csv',
      label: m.table_copy_csv(),
      icon: CopyIcon,
      run: () => {
        copy('csv');
      },
    },
    {
      id: 'copy-markdown',
      label: m.table_copy_markdown(),
      icon: TableIcon,
      run: () => {
        copy('markdown');
      },
    },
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

/** The icon of the board's insights: a button of the row, or a line of "…". */
export const INSIGHTS_ICON = ChartPieIcon;

/**
 * "Insights", where "…" holds them (`open`: in the folded row, where the
 * row has no button for them), for every reader of the board.
 */
export function insightsActions(separated: boolean, open: (() => void) | undefined): MenuAction[] {
  if (!open) return [];
  return [{ id: 'insights', label: m.insights_open(), icon: ChartPieIcon, separated, run: open }];
}

/** The line that opens the board's card templates, for editors; none where `open` is not given. */
export function cardTemplatesActions(
  separated: boolean,
  open: (() => void) | undefined,
): MenuAction[] {
  if (!open) return [];
  return [
    {
      id: 'card-templates',
      label: m.card_template_title(),
      icon: FileTextIcon,
      separated,
      run: open,
    },
  ];
}

/** The line that opens the board's automations, for its admins; none where `open` is not given. */
export function automationsActions(
  separated: boolean,
  open: (() => void) | undefined,
): MenuAction[] {
  if (!open) return [];
  return [{ id: 'automations', label: m.automation_open(), icon: ZapIcon, separated, run: open }];
}

/** The board's own icon and cover in "…", where the page dresses the board: for its editors. */
export interface BoardAppearanceMenu {
  cover: CoverMenu;
  setIcon: (icon: string) => void;
}

/**
 * The board's icon and cover for "…", for its editors alone: the icon its own field,
 * the cover as its banner reports it (`cover`; none while the banner's chunk loads).
 */
export function boardAppearanceMenu(
  board: BoardStore,
  cover: CoverMenu | undefined,
): BoardAppearanceMenu | undefined {
  if (!board.canEdit) return undefined;
  return {
    cover: cover ?? COVER_LOADING,
    setIcon: (icon) => {
      void board.changeBoard((current) => ({ ...current, icon }), 'changeBoardIcon');
    },
  };
}

/**
 * "Add icon", or "Random icon" and "Remove icon" for the board's own emoji, then
 * the cover's lines (`coverMenuActions`).
 */
function appearanceActions(
  board: BoardStore,
  separated: boolean,
  appearance: BoardAppearanceMenu | undefined,
): MenuAction[] {
  if (!appearance) return [];
  const setIcon = appearance.setIcon;
  const random = (): void => {
    setIcon(randomEmoji());
  };
  const icon: MenuAction[] = board.board?.icon
    ? [
        {
          id: 'random-icon',
          label: m.banner_random_icon(),
          icon: ShuffleIcon,
          separated,
          run: random,
        },
        {
          id: 'remove-icon',
          label: m.banner_remove_icon(),
          icon: Trash2Icon,
          run: () => {
            setIcon('');
          },
        },
      ]
    : [{ id: 'add-icon', label: m.banner_add_icon(), icon: SmilePlusIcon, separated, run: random }];
  return [...icon, ...coverMenuActions(appearance.cover, false)];
}

/** What "…" offers beside the tools it holds. */
export interface ViewMenuOptions {
  exportCards: (() => readonly Card[]) | undefined;
  /** Says what came of a copy; without it, the copies are not offered. */
  copying?: CopyStatus | undefined;
  cardHref: ((cardId: string) => string) | undefined;
  onImportSpreadsheet: (() => void) | undefined;
  onOpenRnrStudio: (() => void) | undefined;
  /** Opens the insights from "…"; undefined where the row has a button for them. */
  onOpenInsights: (() => void) | undefined;
  /**
   * Opens the board's card templates manager from "…"; given to editors on non-template
   * boards, and undefined where the row has the split button of "New" for them.
   */
  onOpenCardTemplates?: (() => void) | undefined;
  /** Opens the board's automations; given only to its admins. */
  onOpenAutomations?: (() => void) | undefined;
  /** The board's icon and cover; given to its editors. */
  appearance?: BoardAppearanceMenu | undefined;
}

/**
 * The lines of "…": the tools it holds (`tools`, an editor's), the imports, the
 * file of the view and its copies, then the board's insights, card templates, its
 * automations, and its icon and cover, each kind parted from the one before it.
 */
export function viewMenuActions(
  board: BoardStore,
  view: BoardView,
  tools: readonly MenuAction[],
  options: ViewMenuOptions,
): MenuAction[] {
  const spreadsheet = importSpreadsheetActions(
    board,
    tools.length > 0,
    options.onImportSpreadsheet,
  );
  const studio = rnrStudioActions(
    board,
    tools.length > 0 && spreadsheet.length === 0,
    options.onOpenRnrStudio,
  );
  const importing = [...spreadsheet, ...studio];
  const separated = tools.length > 0 && importing.length === 0;
  const { exportCards, copying } = options;
  const [save, ...others] = viewExportActions(
    board,
    view,
    exportCards,
    options.cardHref,
    separated,
  );
  const copies =
    exportCards && copying && view.fields.viewType === 'table'
      ? copyActions(board, view, exportCards, copying)
      : [];
  const exports = save ? [save, ...copies, ...others] : [];
  const before = [...tools, ...importing, ...exports];
  const insights = insightsActions(before.length > 0, options.onOpenInsights);
  const cardTemplates = cardTemplatesActions(
    before.length > 0 && insights.length === 0,
    options.onOpenCardTemplates,
  );
  const automations = automationsActions(
    before.length > 0 && insights.length === 0 && cardTemplates.length === 0,
    options.onOpenAutomations,
  );
  const listed = [...before, ...insights, ...cardTemplates, ...automations];
  return [...listed, ...appearanceActions(board, listed.length > 0, options.appearance)];
}
