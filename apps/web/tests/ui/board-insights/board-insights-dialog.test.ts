/**
 * The insights dialog as a reader uses it: the cards that ask for attention
 * listed and opened, the open and done cards of a person listed from their
 * bar, the choices that show which is chosen and start over on another view,
 * and the report and the CSV file taken along, each said in the status line.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import BoardInsightsDialog from '$lib/features/board-insights/BoardInsightsDialog.svelte';
import type { InsightsCard } from '$lib/features/board-insights/insights-math.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type { BoardView, DoneRule, PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import {
  card,
  DUE,
  HELPERS,
  OWNER,
  START,
  STATUS,
  TAGS,
} from '../../logic/board-insights/fixtures.ts';

/** Noon on Wednesday 16 December 2026 in Seoul. */
const NOW = Date.UTC(2026, 11, 16, 3);
const RULE: DoneRule = { kind: 'option', propertyId: 'status', optionIds: ['done'] };

/** What the recent completions are read by where the board keeps no date of them. */
const LAST_CHANGE = 'By the last change of each card, not a completion date';

const CARDS = [
  card('Late', { status: 'doing', owner: 'ada', due: { from: '2026-12-13' } }),
  card('Later', { status: 'doing', owner: 'ada', due: { from: '2026-12-15' } }),
  card('Soon', { status: 'planned', due: { from: '2026-12-18' } }),
  card('Finished late', { status: 'done', owner: 'ada', due: { from: '2026-12-01' } }),
].map((one): InsightsCard => ({ ...one, updatedAt: NOW }));

interface Shown {
  cards?: InsightsCard[];
  properties?: PropertyTemplate[];
  doneWhen?: DoneRule | null;
  groupBy?: string;
  /** The cards the view shows, where they are not all of the board's. */
  viewCards?: InsightsCard[];
}

function shown({
  cards = CARDS,
  properties = [STATUS, OWNER, DUE, TAGS],
  doneWhen = RULE,
  groupBy = 'status',
  viewCards = cards,
}: Shown = {}) {
  const people: Record<string, object> = { ada: { id: 'ada', username: 'ada', displayName: '' } };
  const boardOf = (boardId: string) => ({
    boardId,
    workspace: {
      locale: 'en-US',
      regional: { timeZone: 'Asia/Seoul', weekStart: 1 },
      user: (id: string) => people[id],
    },
    board: { title: 'Launch', cardProperties: properties, doneWhen, dueDatePropertyId: 'due' },
    realCards: cards,
    cardsById: new Map(cards.map((one) => [one.id, one])),
    canEdit: true,
    setViewFields: vi.fn(() => Promise.resolve()),
  });
  /** What the dialog is given on a view of a board: made anew each time, as a store read again is. */
  const on = (viewId: string, boardId = 'board-1') => ({
    board: boardOf(boardId) as unknown as BoardStore,
    view: {
      id: viewId,
      title: 'Table',
      fields: { groupBy, filter: { operation: 'and', filters: [] } },
    } as unknown as BoardView,
  });
  const onOpenCard = vi.fn();
  const { rerender } = render(BoardInsightsDialog, {
    open: true,
    ...on('view-1'),
    viewCards,
    onOpenCard,
  });
  /** Closes the dialog, goes to a view, and opens it there. */
  const reopenOn = async (viewId: string, boardId?: string): Promise<void> => {
    await rerender({ open: false });
    await waitFor(() => {
      expect(screen.queryByTestId('board-insights')).toBeNull();
    });
    await rerender(on(viewId, boardId));
    await rerender({ open: true });
    await screen.findByTestId('board-insights');
  };
  return { onOpenCard, on, reopenOn, rerender };
}

const risk = (id: string): HTMLElement => {
  const found = screen
    .getByTestId('insights-risk')
    .querySelector<HTMLElement>(`[data-risk="${id}"]`);
  if (!found) throw new Error(`no group ${id}`);
  return found;
};
const listed = (id: string): string[] =>
  within(risk(id))
    .queryAllByTestId('insights-risk-card')
    .map((one) => one.textContent.trim());

beforeEach(() => {
  vi.spyOn(Date, 'now').mockReturnValue(NOW);
});
afterEach(() => {
  cleanup();
  releaseOverlayEntries();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  void setLocale('en', { reload: false });
});

describe('the cards that ask for attention', () => {
  it('are counted by group, listed when asked, and opened', async () => {
    const { onOpenCard } = shown();
    expect(screen.getByTestId('insights-risk-lead')).toHaveTextContent(
      'Open cards that need attention: 3 of 3',
    );
    const toggle = within(risk('overdue')).getByRole('button', { name: /^Overdue\s+2$/ });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(listed('overdue')).toEqual([]);

    await fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(document.getElementById(toggle.getAttribute('aria-controls') ?? '')).not.toBeNull();
    expect(listed('overdue')).toEqual([
      'Late Dec 13, 2026 (3 days ago) · ada',
      'Later Dec 15, 2026 (yesterday) · ada',
    ]);
    // Each group opens on its own.
    await fireEvent.click(within(risk('unassigned')).getByTestId('insights-risk-toggle'));
    expect(listed('unassigned')).toEqual(['Soon Dec 18, 2026 (in 2 days)']);
    expect(listed('overdue')).toHaveLength(2);

    await fireEvent.click(within(risk('overdue')).getByText('Later'));
    expect(onOpenCard).toHaveBeenCalledExactlyOnceWith('Later');
    await waitFor(() => {
      expect(screen.queryByTestId('board-insights')).toBeNull();
    });
  });

  it('are no button to press where a group has none, and said to be none at all', () => {
    shown({ cards: [card('Fine', { status: 'doing', owner: 'ada' })] });
    expect(screen.getByTestId('insights-risk-lead')).toHaveTextContent(
      'No open card needs attention.',
    );
    expect(within(risk('overdue')).queryByRole('button')).toBeNull();
    expect(within(risk('overdue')).getByTestId('insights-risk-count')).toHaveTextContent('0');
  });

  it('leave out a card done by its status, and say so, on a board with no rule of done', () => {
    shown({ doneWhen: null });
    // The headline counts what the quick filter "Overdue" shows, which knows only the rule.
    const headline = screen.getByTestId('insights-kpis').querySelector('[data-kpi="overdue"]');
    expect(headline).toHaveTextContent('3');
    expect(within(risk('overdue')).getByTestId('insights-risk-count')).toHaveTextContent('2');
    expect(screen.getByTestId('insights-risk-by-status')).toHaveTextContent(
      /left out here, but not out of the counts by deadline: 1$/,
    );
  });

  it('need no such line where the board has the rule', () => {
    shown();
    expect(screen.queryByTestId('insights-risk-by-status')).toBeNull();
  });

  it('are not there on a board of neither dates nor people, nor of no cards', () => {
    shown({ properties: [TAGS] });
    expect(screen.queryByTestId('insights-risk')).toBeNull();
    expect(screen.queryByTestId('insights-load')).toBeNull();
    cleanup();
    shown({ cards: [] });
    expect(screen.getByTestId('insights-empty')).toBeInTheDocument();
    expect(screen.queryByTestId('insights-risk')).toBeNull();
  });

  it('say which date and which people they are read by, as chosen further down', async () => {
    shown({ properties: [STATUS, OWNER, HELPERS, DUE, START] });
    const read = screen.getByTestId('insights-risk-read');
    expect(read).toHaveTextContent('Due date: Due · Person: Owner');
    await fireEvent.change(screen.getByTestId('insights-date-property'), {
      target: { value: 'start' },
    });
    await fireEvent.change(screen.getByTestId('insights-person'), { target: { value: 'helpers' } });
    expect(read).toHaveTextContent('Due date: Start · Person: Helpers');
    cleanup();
    shown({ properties: [STATUS, DUE] });
    expect(screen.getByTestId('insights-risk-read')).toHaveTextContent(/^Due date: Due$/);
  });

  it('come with how much is done, named for what it is read by', () => {
    const completed: PropertyTemplate = { id: 'on', name: 'Completed', type: 'date', options: [] };
    const flow = () =>
      [...screen.getByTestId('insights-flow').children].map((one) =>
        [...one.children].map((part) => part.textContent.trim()),
      );
    shown();
    expect(flow()).toEqual([
      ['Completion rate', '25%', '1 of 4'],
      ['Done cards changed in the last 7 days', '1', LAST_CHANGE],
      ['Done cards changed in the last 30 days', '1', LAST_CHANGE],
    ]);
    cleanup();
    shown({
      cards: [card('x', { status: 'done', on: { from: '2026-12-01' } })],
      properties: [STATUS, DUE, completed],
    });
    expect(flow()).toEqual([
      ['Completion rate', '100%', '1 of 1'],
      ['Completed in the last 7 days', '0', 'By “Completed”'],
      ['Completed in the last 30 days', '1', 'By “Completed”'],
    ]);
    cleanup();
    // The board has lost the due date it named: its first date is the one now, whatever its name.
    // Dated yesterday and last changed long ago, the card tells which of the two is read.
    shown({
      cards: [{ ...card('x', { status: 'done', on: { from: '2026-12-15' } }), updatedAt: 0 }],
      properties: [STATUS, completed],
    });
    expect(screen.getByTestId('insights-risk-read')).toHaveTextContent('Due date: Completed');
    expect(flow()[1]).toEqual(['Done cards changed in the last 7 days', '0', LAST_CHANGE]);
  });

  it('count the completions by the same date in the view and on the board', async () => {
    const completed: PropertyTemplate = { id: 'on', name: 'Completed', type: 'date', options: [] };
    const undated = { ...card('undated', { status: 'done' }), updatedAt: NOW };
    const dated = { ...card('dated', { status: 'done', on: { from: '2026-12-15' } }) };
    const flow = () =>
      [...screen.getByTestId('insights-flow').children]
        .slice(1)
        .map((one) => [...one.children].map((part) => part.textContent.trim()).join(' | '));
    shown({
      cards: [undated, dated],
      viewCards: [undated],
      properties: [STATUS, DUE, completed],
    });
    expect(flow()).toEqual([
      'Completed in the last 7 days | 0 | By “Completed”',
      'Completed in the last 30 days | 0 | By “Completed”',
      'Done cards with no “Completed” date | 1',
    ]);
    await fireEvent.click(screen.getByTestId('insights-scope-all'));
    expect(flow()).toEqual([
      'Completed in the last 7 days | 1 | By “Completed”',
      'Completed in the last 30 days | 1 | By “Completed”',
      'Done cards with no “Completed” date | 1',
    ]);
  });
});

describe('the choices', () => {
  it('press the one chosen, without the classes the dark theme would win over', async () => {
    shown();
    const pressed = (): (string | null)[] =>
      screen
        .getAllByRole('button', { pressed: true })
        .filter((one) => one.dataset.slot === 'button')
        .map((one) => one.getAttribute('data-testid'));
    expect(pressed()).toEqual([
      'insights-scope-view',
      'insights-chart-bar',
      'insights-aging-edited',
    ]);
    await fireEvent.click(screen.getByTestId('insights-scope-all'));
    await fireEvent.click(screen.getByTestId('insights-chart-donut'));
    expect(pressed()).toEqual([
      'insights-scope-all',
      'insights-chart-donut',
      'insights-aging-edited',
    ]);
    for (const id of ['insights-scope-all', 'insights-chart-donut']) {
      // In the dark `dark:bg-input/30` of the outline button is as specific, and comes later.
      expect(screen.getByTestId(id).className).not.toContain('aria-pressed:');
    }
  });

  it('turn the donut off, and say why, where a card can have several values', async () => {
    shown();
    await fireEvent.change(screen.getByTestId('insights-group-by'), { target: { value: 'tags' } });
    const donut = screen.getByTestId('insights-chart-donut');
    expect(donut).toBeDisabled();
    expect(donut).toHaveAccessibleDescription(/several values/);
  });
});

describe('what was chosen on a view', () => {
  const pressed = (id: string) => screen.getByTestId(id).getAttribute('aria-pressed') === 'true';
  const value = (id: string) => screen.getByTestId<HTMLSelectElement>(id).value;
  /** Everything a reader may choose: the scope, each property, the chart, and a part whose cards are listed. */
  async function choose(): Promise<void> {
    const pick = (id: string, to: string) =>
      fireEvent.change(screen.getByTestId(id), { target: { value: to } });
    await fireEvent.click(screen.getByTestId('insights-scope-all'));
    await pick('insights-group-by', 'owner');
    await pick('insights-date-property', 'start');
    await pick('insights-person', 'helpers');
    await pick('insights-status-property', '');
    await fireEvent.click(screen.getByTestId('insights-chart-donut'));
    const part = within(screen.getByTestId('insights-donut')).getAllByRole('button')[0];
    if (!part) throw new Error('the donut has no part');
    await fireEvent.click(part);
  }
  const chosen = () => ({
    all: pressed('insights-scope-all'),
    donut: pressed('insights-chart-donut'),
    groupBy: value('insights-group-by'),
    date: value('insights-date-property'),
    person: value('insights-person'),
    split: value('insights-status-property'),
    listed: screen.queryByTestId('insights-drill') !== null,
  });
  const MINE = {
    all: true,
    donut: true,
    groupBy: 'owner',
    date: 'start',
    person: 'helpers',
    split: '',
    listed: true,
  };
  const FRESH = {
    all: false,
    donut: false,
    groupBy: 'status',
    date: 'due',
    person: 'owner',
    split: 'status',
    listed: false,
  };
  const everything = { properties: [STATUS, OWNER, HELPERS, DUE, START, TAGS] };

  beforeEach(() => {
    // jsdom lays nothing out, and a chart is drawn at the width of its box.
    vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(600);
  });

  it.each([
    ['another view of the board', 'view-2', 'board-1'],
    ['another board', 'view-1', 'board-2'],
  ])('starts over on %s', async (_where, viewId, boardId) => {
    const { reopenOn } = shown(everything);
    expect(chosen()).toEqual(FRESH);
    await choose();
    expect(chosen()).toEqual(MINE);
    await reopenOn(viewId, boardId);
    expect(chosen()).toEqual(FRESH);
  });

  it('is kept on the same view, closed and opened again or read again from the server', async () => {
    const { on, reopenOn, rerender } = shown(everything);
    await choose();
    await rerender(on('view-1'));
    expect(chosen()).toEqual(MINE);
    await reopenOn('view-1');
    expect(chosen()).toEqual(MINE);
  });

  it('starts over where the view goes while the dialog is open, its lists closed', async () => {
    const { on, rerender } = shown(everything);
    await choose();
    // The cards are of "Start" now, which none has: the unassigned are the ones to list.
    await fireEvent.click(within(risk('unassigned')).getByTestId('insights-risk-toggle'));
    expect(listed('unassigned').length).toBeGreaterThan(0);
    await rerender(on('view-2'));
    expect(chosen()).toEqual(FRESH);
    expect(listed('unassigned')).toEqual([]);
  });
});

describe('what is taken along', () => {
  it('is the report on the clipboard, with the cards by name', async () => {
    const writeText = vi.fn((_text: string) => Promise.resolve());
    vi.stubGlobal(
      'navigator',
      Object.assign(Object.create(navigator), { clipboard: { writeText } }),
    );
    shown({ groupBy: 'owner' });
    await fireEvent.click(screen.getByTestId('insights-copy-markdown'));
    const status = screen.getByTestId('insights-status');
    expect(status).toHaveAttribute('role', 'status');
    await waitFor(() => {
      expect(status).toHaveTextContent('The Markdown report is on the clipboard.');
    });
    const report = writeText.mock.calls[0]?.[0] ?? '';
    expect(report).toContain('| Late | Dec 13, 2026 (3 days ago) | ada |');
    // Counted by the owner, the report has the status as well.
    expect(report).toContain('## Distribution: Status');
    expect(report).toContain('## Distribution: Owner');
  });

  it('is one CSV file of the counts and the cards, named and counted in the status line', async () => {
    const blobs: Blob[] = [];
    vi.stubGlobal(
      'URL',
      Object.assign(URL, {
        createObjectURL: (blob: Blob) => `blob:${String(blobs.push(blob))}`,
        revokeObjectURL: () => undefined,
      }),
    );
    let saved = '';
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      saved = this.download;
    });
    shown();
    await fireEvent.click(screen.getByTestId('insights-download-csv'));
    expect(saved).toBe('Launch Insights 2026-12-16.csv');
    expect(screen.getByTestId('insights-status')).toHaveTextContent(
      'Saved: Launch Insights 2026-12-16.csv (cards: 4)',
    );
    expect(blobs[0]?.type).toBe('text/csv;charset=utf-8');
    const text = await blobs[0]?.text();
    expect(text).toContain('"Assignee (Owner)","Due date (Due)","Days left (Due)"');
    expect(text).toContain('"Summary","Cards counted: Current view filter",4,1');
    expect(text).toContain('"Card","Late",1,0,"In progress","ada","2026-12-13",-3,"Overdue"');
  });
});

it('says the same in Korean', () => {
  void setLocale('ko', { reload: false });
  shown();
  expect(screen.getByTestId('insights-risk')).toHaveTextContent(
    '완료되지 않은 카드 3개 중 3개를 살펴봐야 합니다.',
  );
  expect(risk('dueSoon')).toHaveTextContent('3일 안에 마감');
  expect(screen.getByTestId('insights-download-csv')).toHaveTextContent('CSV 내려받기');
});
