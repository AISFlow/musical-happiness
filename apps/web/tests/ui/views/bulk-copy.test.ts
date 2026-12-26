/**
 * The copies in the bar of a selection (features/views/BulkBar.svelte): the
 * selected cards as CSV and as a Markdown table, in the order the view shows
 * them whatever order they were selected in, and what is said of each copy.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import BulkBar from '$lib/features/views/BulkBar.svelte';
import { Selection } from '$lib/features/views/selection.svelte.ts';

import { openFirstBoard, setup } from '../../state/support.ts';

import { cardCalled, fakeClipboard, PLAN, viewCalled } from './plan-seed.ts';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

async function mount(): Promise<void> {
  const { board } = await openFirstBoard(setup([PLAN]));
  const view = viewCalled(board, 'Table');
  const order = ['Alpha', '=1+1 | Beta', 'Gamma'].map((title) => cardCalled(board, title).id);
  const selection = new Selection(() => order);
  // The last first.
  for (const at of [1, 0]) selection.toggle(order[at] ?? '');
  render(BulkBar, { props: { board, view, selection } });
}

const press = (format: string): Promise<boolean> => {
  const button = document.querySelector<HTMLElement>(`[data-bulk-copy="${format}"]`);
  if (!button) throw new Error(`no copy as ${format}`);
  return fireEvent.click(button);
};
const status = (): HTMLElement => screen.getByTestId('bulk-status');

describe('the copies of a selection', () => {
  it('give CSV in the order of the view, with a formula guarded', async () => {
    const writeText = fakeClipboard();
    await mount();
    await press('csv');
    await waitFor(() => {
      expect(status()).toHaveTextContent('Copied as CSV. Cards: 2');
    });
    expect(status()).toHaveAttribute('role', 'status');
    expect(writeText.mock.calls[0]?.[0]).toBe(
      [
        '"Title","Status","Hours","Ready"',
        '"Alpha","To do",3,"TRUE"',
        `"'=1+1 | Beta","To do",5,"FALSE"`,
      ].join('\r\n'),
    );
  });

  it('give a Markdown table, with a pipe kept in its cell', async () => {
    const writeText = fakeClipboard();
    await mount();
    await press('markdown');
    await waitFor(() => {
      expect(status()).toHaveTextContent('Copied as a Markdown table. Cards: 2');
    });
    expect(writeText.mock.calls[0]?.[0].split('\n')).toEqual([
      '| Title | Status | Hours | Ready |',
      '| --- | --- | ---: | --- |',
      '| Alpha | To do | 3 | TRUE |',
      '| =1+1 \\| Beta | To do | 5 | FALSE |',
    ]);
  });

  it('say that the browser refused, where it did', async () => {
    fakeClipboard(true);
    await mount();
    await press('csv');
    await waitFor(() => {
      expect(status()).toHaveTextContent('Not copied.');
    });
  });
});
