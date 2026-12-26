/**
 * The summary row of a table (features/views/table/TableSummaryRow.svelte): what
 * each kind of column says before anything is chosen, the calculations a press
 * offers whoever may change the view, and that it offers nobody else any.
 */
import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';

import { READ_ONLY_PERMISSIONS } from '$lib/state/backend.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { openFirstBoard, setup } from '../../state/support.ts';
import { PLAN, viewCalled } from '../views/plan-seed.ts';

import TableHarness from './TableHarness.svelte';

afterEach(() => {
  cleanup();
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

  it('says what the view says to a reader who may not change it, and offers nothing', async () => {
    await mount(true);
    expect(cell('ready')).toHaveTextContent(/33\s*%/);
    await fireEvent.click(cell('hours'));
    await tick();
    expect(document.querySelector('[role="menu"]')).toBeNull();
  });
});
