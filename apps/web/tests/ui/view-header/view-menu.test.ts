/**
 * The "…" of a board's header: "Add cover" for its editors, which the board page
 * offers there because its banner draws nothing until the board has a cover.
 */
import { describe, expect, it, vi } from 'vitest';

import { viewMenuActions, type ViewMenuOptions } from '$lib/features/view-header/view-export.ts';
import type { BoardView } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

// Nothing of the board or the view is read where no import, export or tool is offered.
const board = {} as unknown as BoardStore;
const view = {} as BoardView;
const none: ViewMenuOptions = {
  exportCards: undefined,
  cardHref: undefined,
  onImportSpreadsheet: undefined,
  onOpenRnrStudio: undefined,
  onOpenInsights: undefined,
};

describe('the "…" of a board', () => {
  it('offers its editors a cover, parted from what comes before it', () => {
    const add = vi.fn();
    const actions = viewMenuActions(board, view, [], {
      ...none,
      onOpenInsights: () => undefined,
      onAddCover: add,
    });
    expect(actions.map((action) => action.id)).toEqual(['insights', 'add-cover']);
    const cover = actions.at(-1);
    expect(cover?.separated).toBe(true);
    cover?.run?.();
    expect(add).toHaveBeenCalledOnce();
  });

  it('offers no cover where it is not given, to a reader', () => {
    expect(viewMenuActions(board, view, [], none)).toEqual([]);
  });
});
