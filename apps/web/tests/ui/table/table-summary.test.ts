/**
 * The summary row of a table (features/views/table/TableSummaryRow.svelte): what
 * each kind of column says before anything is chosen, the calculations a press
 * offers, and whose the choice is: the view's for whoever may change it, the
 * reader's own, on this device, for anyone else.
 */
import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { OwnChoices } from '$lib/features/views/own-choices.svelte.ts';
import { READ_ONLY_PERMISSIONS } from '$lib/state/backend.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { VIEW_READER } from '$lib/state/view-looks.ts';

import { openFirstBoard, setup } from '../../state/support.ts';
import { PLAN, viewCalled } from '../views/plan-seed.ts';

import TableHarness from './TableHarness.svelte';

afterEach(() => {
  cleanup();
  localStorage.clear();
});

const cell = (column: string): HTMLElement => {
  const found = document.querySelector<HTMLElement>(
    `[data-row="calculations"] [data-col="${column}"]`,
  );
  if (!found) throw new Error(`no calculation under "${column}"`);
  return found;
};

async function mount(readOnly = false): Promise<{ board: BoardStore; viewId: string }> {
  const { board } = await openFirstBoard(setup([PLAN]));
  // This device is signed in as the reader: what they choose is kept on it.
  localStorage.setItem(VIEW_READER, board.workspace.me?.id ?? '');
  if (readOnly) board.permissions = { ...READ_ONLY_PERMISSIONS };
  const viewId = viewCalled(board, 'Table').id;
  render(TableHarness, { props: { board, viewId } });
  return { board, viewId };
}

/** Opens the calculations of a column and gives the lines of the menu, by calculation. */
async function offered(column: string): Promise<Map<string, HTMLElement>> {
  await fireEvent.click(cell(column));
  return waitFor(() => {
    const lines = [...document.querySelectorAll<HTMLElement>('[role^="menuitem"][data-action]')];
    expect(lines.length).toBeGreaterThan(0);
    return new Map(lines.map((line) => [line.dataset.action ?? '', line]));
  });
}

async function choose(column: string, calculation: string): Promise<void> {
  const line = (await offered(column)).get(calculation);
  if (!line) throw new Error(`"${column}" offers no ${calculation}`);
  await fireEvent.click(line);
}

describe('the summary row of a table', () => {
  it('counts the cards and how many are ticked before anything is chosen, and adds up nothing', async () => {
    await mount();
    expect(cell('__title')).toHaveTextContent(/Count\s*3/);
    expect(cell('ready')).toHaveAttribute('data-calculation', 'percentChecked');
    expect(cell('ready')).toHaveTextContent(/33\s*%/);
    expect(cell('hours')).toHaveAttribute('data-calculation', 'none');
    expect(cell('status')).toHaveAttribute('data-calculation', 'none');
  });

  it('offers a column of numbers its sum, average and ends, and says the one chosen', async () => {
    const { board, viewId } = await mount();
    const lines = await offered('hours');
    for (const each of ['sum', 'average', 'min', 'max']) expect(lines.has(each)).toBe(true);
    await fireEvent.click(lines.get('average') ?? cell('hours'));
    await waitFor(() => {
      expect(cell('hours')).toHaveTextContent(/Average\s*4/);
    });
    expect(board.view(viewId)?.fields.columnCalculations).toEqual({ hours: 'average' });
  });

  it('says nothing under a checkbox once an editor chose that, and stays so', async () => {
    const { board, viewId } = await mount();
    await choose('ready', 'none');
    await waitFor(() => {
      expect(cell('ready')).toHaveAttribute('data-calculation', 'none');
    });
    expect(board.view(viewId)?.fields.columnCalculations).toEqual({ ready: 'none' });
  });

  it("keeps a reader's choice to themselves: the view and the server hear nothing of it", async () => {
    const { board, viewId } = await mount(true);
    const setViewFields = vi.spyOn(board, 'setViewFields');
    await choose('hours', 'max');
    await waitFor(() => {
      expect(cell('hours')).toHaveTextContent(/Max\s*5/);
    });
    expect(setViewFields).not.toHaveBeenCalled();
    expect(board.view(viewId)?.fields.columnCalculations).toEqual({});

    // The one that says nothing is a choice too, over what the column says at first.
    await choose('ready', 'none');
    await waitFor(() => {
      expect(cell('ready')).toHaveAttribute('data-calculation', 'none');
    });

    // Another visit of theirs on this device reads both back, and nobody else's does.
    const visit = new OwnChoices('table-calculation');
    const reader = board.workspace.me?.id;
    expect(visit.get(reader, viewId, 'hours')).toBe('max');
    expect(visit.get(reader, viewId, 'ready')).toBe('none');
    expect(visit.get('another', viewId, 'hours')).toBeUndefined();
  });
});
