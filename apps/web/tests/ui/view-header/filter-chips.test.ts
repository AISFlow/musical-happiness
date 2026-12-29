/**
 * What a view's own filter narrows it by, as chips under its header
 * (features/view-header/FilterChips.svelte, filter-text.ts), and the copies of
 * the cards it shows in its "…": over the real stores and the in-memory backend.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';

import { filterText, type FilterReader } from '$lib/features/view-header/filter-text.ts';
import ViewHeader from '$lib/features/view-header/ViewHeader.svelte';
import { pane } from '$lib/layout/room.svelte.ts';
import { DONE_FILTER_ID } from '$lib/logic/filter-done.ts';
import type { BoardView, FilterClause, FilterGroup } from '$lib/logic/wire.ts';
import { READ_ONLY_PERMISSIONS } from '$lib/state/backend.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { eraseUser } from '$lib/state/memory/users.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

import { openFirstBoard, setup } from '../../state/support.ts';
import { cardCalled, fakeClipboard, PLAN, viewCalled } from '../views/plan-seed.ts';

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

  it('are not there where any one condition is enough and one has no value: every card shows', async () => {
    const { board } = await mount(group('or', ALPHA, clause('title', 'contains')));
    const shown = viewCalled(board, 'Table');
    expect(board.cardsOf(shown)).toHaveLength(board.cards.length);
    expect(chips()).toEqual([]);
  });

  it('stand under a tool whose popover opens at the first click, before its editor is loaded', async () => {
    await mount(group('and', ALPHA));
    const tool = document.querySelector('[data-tool="filter"]');
    if (!tool) throw new Error('no tool of the filter');
    expect(screen.queryByTestId('filter-editor')).toBeNull();
    await fireEvent.click(tool);
    const popover = document.querySelector('[data-presentation="popover"]');
    expect(popover).not.toBeNull();
    // Still cold: no test before this one in the file has opened the filter.
    expect(screen.queryByTestId('filter-editor')).toBeNull();
    // The editor comes into the popover that is open already.
    expect(popover).toContainElement(await screen.findByTestId('filter-editor'));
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

  it('hand the focus to the search field where it stands over the tools of a narrow pane', async () => {
    const root = document.documentElement.style;
    root.setProperty('--container-view-row', '40rem');
    root.fontSize = '16px';
    pane.width = 390;
    onTestFinished(() => {
      root.removeProperty('--container-view-row');
      root.fontSize = '';
      pane.width = 0;
    });
    const { stored } = await mount(group('and', ALPHA));
    await fireEvent.click(screen.getByRole('button', { name: 'Search cards' }));
    clear('Title contains Alpha').focus();
    await fireEvent.click(clear('Title contains Alpha'));
    expect(stored()?.filters).toEqual([]);
    await waitFor(() => {
      expect(screen.getByRole('searchbox', { name: 'Search cards' })).toHaveFocus();
    });
  });

  it('name a person whose account was deleted as that, not with nothing', async () => {
    const owner = { id: 'owner', name: 'Owner', type: 'person' as const, options: [] };
    const plan = { ...PLAN, board: { ...PLAN.board } };
    plan.board.cardProperties = [...PLAN.board.cardProperties, owner];
    const made = setup([plan]);
    await made.workspace.load();
    const gone = [...made.world.users.keys()].find((id) => id !== made.workspace.me?.id) ?? '';
    eraseUser(made.world, gone);
    const workspace = new Workspace({
      backend: made.backend,
      locale: () => 'en',
      goneUserName: () => 'Deleted user',
    });
    const { board } = await openFirstBoard({ ...made, workspace });
    await workspace.learnUsers([gone]);
    const view = viewCalled(board, 'Table');
    await board.setViewFields(view.id, {
      filter: group(
        'and',
        clause('owner', 'includes', gone),
        clause('owner', 'includes', 'nobody'),
      ),
    });
    render(Harness, { props: { board, viewId: view.id } });
    expect(chips()).toEqual(['Owner: Deleted user', 'Owner: Unknown user']);
    expect(clear('Owner: Deleted user')).toBeInTheDocument();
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
    doneWhen: { kind: 'option', propertyId: 'status', optionIds: ['done'] },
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
  /** Opens "…" over a view that shows the cards to do, or as `fields` say, once `prepare` is through. */
  async function openMore(
    title: string,
    fields: Partial<BoardView['fields']> = {},
    prepare?: (board: BoardStore) => Promise<unknown>,
  ): Promise<void> {
    const { board } = await openFirstBoard(setup([PLAN]));
    await prepare?.(board);
    const view = viewCalled(board, title);
    const shown = {
      ...view,
      fields: { ...view.fields, filter: group('and', TODO), ...fields },
    };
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
  async function press(id: string): Promise<void> {
    const found = line(id);
    if (!found) throw new Error(`"…" offers no ${id}`);
    await fireEvent.click(found);
  }

  it('give the cards the view shows, those its filter leaves out left out, and say so', async () => {
    const writeText = fakeClipboard();
    await openMore('Table');
    await press('copy-markdown');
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

  it('have the rows group by group, without a group the view hides, and count those', async () => {
    const writeText = fakeClipboard();
    const everything = group('and');
    await openMore('Table', {
      filter: everything,
      groupBy: 'status',
      visibleGroups: ['done', 'todo'],
    });
    await press('copy-csv');
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledOnce();
    });
    const titles = (): string[] =>
      (writeText.mock.lastCall?.[0] ?? '').split('\r\n').map((row) => row.split(',')[0] ?? '');
    expect(titles()).toEqual(['"Title"', '"Gamma"', '"Alpha"', '"\'=1+1 | Beta"']);
    cleanup();

    await openMore('Table', {
      filter: everything,
      groupBy: 'status',
      visibleGroups: ['done'],
      hiddenGroups: ['todo'],
    });
    await press('copy-csv');
    await waitFor(() => {
      expect(screen.getByTestId('copy-status')).toHaveTextContent('Cards: 1');
    });
    expect(titles()).toEqual(['"Title"', '"Gamma"']);
  });

  it('have a sub-card under its card, whatever stands between them on the board', async () => {
    const writeText = fakeClipboard();
    await openMore('Table', { filter: group('and') }, (board) =>
      board.changeCard(cardCalled(board, 'Gamma').id, (card) => ({
        ...card,
        parentId: cardCalled(board, 'Alpha').id,
      })),
    );
    await press('copy-csv');
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledOnce();
    });
    const rows = (writeText.mock.lastCall?.[0] ?? '').split('\r\n');
    expect(rows.map((row) => row.split(',')[0])).toEqual([
      '"Title"',
      '"Alpha"',
      '"Gamma"',
      '"\'=1+1 | Beta"',
    ]);
  });

  it('are not offered by a view that is no table, which still saves its file', async () => {
    await openMore('Board');
    expect(line('export-csv')).not.toBeNull();
    expect(line('copy-csv')).toBeNull();
    expect(line('copy-markdown')).toBeNull();
  });
});
