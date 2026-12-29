/**
 * The "…" of a board's header: the board's own icon and its cover for its editors,
 * which the board page offers there because its banner draws nothing until the board
 * has a cover. Each line does what it says, or is not there: "Add cover" waits while
 * the cover is read, and a cover that could not be read is not offered to be replaced;
 * on the board page itself, the lines write the board's icon and put its cover on.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import BoardPage from '../../../src/app/BoardPage.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import type { CoverState } from '$lib/components/page-banner/cover-menu.ts';
import { viewMenuActions, type ViewMenuOptions } from '$lib/features/view-header/view-export.ts';
import type { BoardView } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { openFirstBoard } from '../../state/support.ts';

afterEach(() => {
  vi.unstubAllGlobals();
  cleanup();
});

// Nothing of the board but its icon is read where no import, export or tool is offered.
const boardWith = (icon: string) => ({ board: { icon } }) as unknown as BoardStore;
const view = {} as BoardView;
const none: ViewMenuOptions = {
  exportCards: undefined,
  cardHref: undefined,
  onImportSpreadsheet: undefined,
  onOpenRnrStudio: undefined,
  onOpenInsights: undefined,
};

function editing(state: CoverState) {
  const cover = { state, add: vi.fn(), remove: vi.fn() };
  const setIcon = vi.fn();
  return { cover, setIcon, options: { ...none, appearance: { cover, setIcon } } };
}

describe('the "…" of a board', () => {
  it('offers its editors an icon and a cover, parted from what comes before them', () => {
    const { cover, setIcon, options } = editing('none');
    const actions = viewMenuActions(boardWith(''), view, [], {
      ...options,
      onOpenInsights: () => undefined,
    });
    expect(actions.map((action) => action.id)).toEqual(['insights', 'add-icon', 'add-cover']);
    const [, addIcon, addCover] = actions;
    expect([addIcon?.separated, addCover?.separated, addCover?.disabled]).toEqual([
      true,
      false,
      false,
    ]);
    addIcon?.run?.();
    expect(setIcon).toHaveBeenCalledWith(expect.stringMatching(/\S/u));
    addCover?.run?.();
    expect(cover.add).toHaveBeenCalledOnce();
  });

  it('changes or removes the icon and the cover a board has', () => {
    const { cover, setIcon, options } = editing('set');
    const actions = viewMenuActions(boardWith('🗓️'), view, [], options);
    expect(actions.map((action) => action.id)).toEqual([
      'random-icon',
      'remove-icon',
      'change-cover',
      'remove-cover',
    ]);
    const byId = (id: string) => actions.find((action) => action.id === id);
    byId('random-icon')?.run?.();
    byId('remove-icon')?.run?.();
    expect(setIcon.mock.calls.map(([icon]) => icon !== '')).toEqual([true, false]);
    byId('change-cover')?.run?.();
    byId('remove-cover')?.run?.();
    expect([cover.add.mock.calls.length, cover.remove.mock.calls.length]).toEqual([1, 1]);
  });

  it('shows "Add cover" waiting while the cover is read, and none once it could not be', () => {
    const loading = viewMenuActions(boardWith(''), view, [], editing('loading').options);
    expect(loading.find((action) => action.id === 'add-cover')?.disabled).toBe(true);
    const failed = viewMenuActions(boardWith(''), view, [], editing('failed').options);
    expect(failed.map((action) => action.id)).toEqual(['add-icon']);
  });

  it('offers no icon or cover where they are not given, to a reader', () => {
    expect(viewMenuActions(boardWith('🗓️'), view, [], none)).toEqual([]);
  });
});

describe('the "…" of a board page', () => {
  it("sets, changes and removes the board's own icon, and puts a cover on it", async () => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
    const { workspace, world, board } = await openFirstBoard();
    const first = board.orderedViews[0];
    if (!first) throw new Error('expected a view');
    history.replaceState(null, '', `/w/${world.workspace.id}/boards/${board.boardId}/${first.id}`);
    const router = new Router('');
    const stop = router.listen();
    // A menu is placed by measuring its button, which a simulated page does not: its lines
    // are found by their `data-action` (`header.support.ts` says more).
    const more = async (line: string): Promise<void> => {
      const trigger = screen.getByTestId('view-header').querySelector('[data-tool="more"]');
      if (!(trigger instanceof HTMLElement)) throw new Error('no "…" in the header');
      await fireEvent.pointerDown(trigger, { button: 0, ctrlKey: false, pointerType: 'mouse' });
      await fireEvent.click(trigger, { detail: 1 });
      const item = await waitFor(() => {
        const found = document.querySelector<HTMLElement>(`[data-action="${line}"]`);
        if (!found) throw new Error(`no line ${line} in "…"`);
        expect(found).not.toHaveAttribute('aria-disabled', 'true');
        return found;
      });
      await fireEvent.click(item);
    };
    try {
      render(BoardPage, { workspace, router });
      await screen.findByTestId('board-page');
      const iconIs = async (check: (icon: string | undefined) => void): Promise<void> => {
        await waitFor(() => {
          check(board.board?.icon);
        });
      };
      await more('add-icon');
      await iconIs((icon) => {
        expect(icon).toMatch(/\S/u);
      });
      await more('random-icon');
      await iconIs((icon) => {
        expect(icon).toMatch(/\S/u);
      });
      await more('remove-icon');
      await iconIs((icon) => {
        expect(icon).toBe('');
      });
      expect(screen.queryByTestId('page-cover-banner')).toBeNull();
      await more('add-cover');
      expect(await screen.findByTestId('page-cover-banner')).toHaveAttribute(
        'data-cover-kind',
        'gradient',
      );
      await more('remove-cover');
      await waitFor(() => {
        expect(screen.queryByTestId('page-cover-banner')).toBeNull();
      });
    } finally {
      stop();
    }
  });
});
