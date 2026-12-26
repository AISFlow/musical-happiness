/**
 * What a view's own filter narrows it by, as chips under its header
 * (features/view-header/FilterChips.svelte, filter-text.ts), and the copies of
 * the cards it shows in its "…": over the real stores and the in-memory backend.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { filterText, type FilterReader } from '$lib/features/view-header/filter-text.ts';
import ViewHeader from '$lib/features/view-header/ViewHeader.svelte';
import { DONE_FILTER_ID } from '$lib/logic/filter-done.ts';
import type { FilterClause, FilterGroup } from '$lib/logic/wire.ts';
import { READ_ONLY_PERMISSIONS } from '$lib/state/backend.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { openFirstBoard, setup } from '../../state/support.ts';
import { fakeClipboard, PLAN, viewCalled } from '../views/plan-seed.ts';

import Harness from './Harness.svelte';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const clause = (propertyId: string, condition: string, ...values: string[]): FilterClause =>
  ({ propertyId, condition, values }) as FilterClause;
const group = (operation: 'and' | 'or', ...filters: FilterGroup['filters']): FilterGroup => ({
  operation,
  filters,
});

const TODO = clause('status', 'includes', 'todo');
const ALPHA = clause('title', 'contains', 'Alpha');

async function mount(
  filter: FilterGroup,
  readOnly = false,
): Promise<{ board: BoardStore; stored: () => FilterGroup | undefined }> {
  const { board } = await openFirstBoard(setup([PLAN]));
  const view = viewCalled(board, 'Table');
  await board.setViewFields(view.id, { filter }, 'filter');
  if (readOnly) board.permissions = { ...READ_ONLY_PERMISSIONS };
  render(Harness, { props: { board, viewId: view.id } });
  return { board, stored: () => board.view(view.id)?.fields.filter };
}

const chips = (): string[] =>
  [...document.querySelectorAll('[data-filter-chip]')].map((chip) => chip.textContent.trim());
const clear = (text: string): HTMLElement =>
  screen.getByRole('button', { name: `Clear filter: ${text}` });

describe('the chips of a filter', () => {
  it('say each condition, and nothing of one that has no value yet', async () => {
    await mount(group('and', TODO, clause('status', 'includes'), ALPHA));
    expect(chips()).toEqual(['Status: To do', 'Title contains Alpha']);
    expect(screen.getByRole('group', { name: 'What narrows this view' })).toBeInTheDocument();
  });

  it('are not there where the view has no filter', async () => {
    await mount(group('and'));
    expect(screen.queryByTestId('filter-chips')).toBeNull();
  });

  it('take one condition out in one step of undo, and hand the focus to the next', async () => {
    const { board, stored } = await mount(group('and', TODO, ALPHA));
    await fireEvent.click(clear('Status: To do'));
    expect(stored()?.filters).toEqual([ALPHA]);
    await waitFor(() => {
      expect(clear('Title contains Alpha')).toHaveFocus();
    });
    await board.workspace.undoLast();
    expect(chips()).toEqual(['Status: To do', 'Title contains Alpha']);
  });

  it('clear all of them at once, and hand the focus to the tool of the filter', async () => {
    const { stored } = await mount(group('or', TODO, ALPHA));
    expect(screen.getByTestId('filter-chips')).toHaveTextContent(/^Any of:/);
    await fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
    expect(stored()?.filters).toEqual([]);
    expect(screen.queryByTestId('filter-chips')).toBeNull();
    await waitFor(() => {
      expect(document.querySelector('[data-tool="filter"]')).toHaveFocus();
    });
  });

  it('are read, not changed, by a reader who may not change the view', async () => {
    await mount(group('and', TODO), true);
    expect(chips()).toEqual(['Status: To do']);
    expect(within(screen.getByTestId('filter-chips')).queryByRole('button')).toBeNull();
  });
});

describe('a condition in words', () => {
  const reader: FilterReader = {
    templates: PLAN.board.cardProperties,
    locale: 'en',
    timeZone: 'Asia/Seoul',
    personName: () => 'Someone',
    now: Date.UTC(2026, 11, 16, 3),
  };

  it.each<[string, FilterClause | FilterGroup, string | undefined]>([
    ['several options', clause('status', 'includes', 'todo', 'done'), 'Status: To do or Done'],
    ['an option deleted since', clause('status', 'includes', 'old'), 'Status: (Deleted option)'],
    ['a condition without a value', clause('due', 'isNotSet'), 'Due is not set'],
    ['a property deleted since', clause('old', 'includes', 'x'), '(Deleted property)'],
    ['a card not done', clause(DONE_FILTER_ID, 'isNotSet'), 'Not done'],
    [
      'a group in a group',
      group('or', TODO, group('and', ALPHA, clause('due', 'isSet'))),
      'Status: To do or (Title contains Alpha and Due is set)',
    ],
    ['a group that narrows nothing', group('and', clause('status', 'includes')), undefined],
  ])('says %s', (_, part, text) => {
    expect(filterText(part, reader)).toBe(text);
  });
});

describe('the copies in the "…" of a table', () => {
  /** Opens "…" over a view that shows the cards to do. */
  async function openMore(title: string): Promise<void> {
    const { board } = await openFirstBoard(setup([PLAN]));
    const view = viewCalled(board, title);
    const shown = { ...view, fields: { ...view.fields, filter: group('and', TODO) } };
    render(ViewHeader, {
      props: {
        board,
        view: shown,
        search: '',
        viewHref: (id) => `/view/${id}`,
        onOpenView: vi.fn(),
        onAddCard: vi.fn(),
        exportCards: () => board.filteredCardsOf(shown),
      },
    });
    const more = document.querySelector<HTMLElement>('[data-tool="more"]');
    if (!more) throw new Error('no "…" in the header');
    await fireEvent.pointerDown(more, { button: 0, ctrlKey: false, pointerType: 'mouse' });
    await fireEvent.click(more, { detail: 1 });
    await tick();
  }
  const line = (id: string) => document.querySelector<HTMLElement>(`[data-action="${id}"]`);

  it('give the cards the view shows, those its filter leaves out left out, and say so', async () => {
    const writeText = fakeClipboard();
    await openMore('Table');
    const copy = line('copy-markdown');
    if (!copy) throw new Error('"…" offers no copy');
    await fireEvent.click(copy);
    await waitFor(() => {
      expect(screen.getByTestId('copy-status')).toHaveTextContent(
        'Copied as a Markdown table. Cards: 2',
      );
    });
    expect(writeText.mock.calls[0]?.[0].split('\n').slice(2)).toEqual([
      '| Alpha | To do | 3 | TRUE |',
      '| =1+1 \\| Beta | To do | 5 | FALSE |',
    ]);
  });

  it('are not offered by a view that is no table, which still saves its file', async () => {
    await openMore('Board');
    expect(line('export-csv')).not.toBeNull();
    expect(line('copy-csv')).toBeNull();
    expect(line('copy-markdown')).toBeNull();
  });
});
