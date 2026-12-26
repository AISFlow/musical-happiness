/**
 * The insights dialog as a reader uses it: the cards that ask for attention
 * listed and opened, the open and done cards of a person listed from their
 * bar, the choices that show which is chosen, and the report and the CSV file
 * taken along, each said in the status line.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import BoardInsightsDialog from '$lib/features/board-insights/BoardInsightsDialog.svelte';
import type { InsightsCard } from '$lib/features/board-insights/insights-math.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type { BoardView, DoneRule, PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { card, DUE, OWNER, STATUS, TAGS } from '../../logic/board-insights/fixtures.ts';

/** Noon on Wednesday 16 December 2026 in Seoul. */
const NOW = Date.UTC(2026, 11, 16, 3);
const RULE: DoneRule = { kind: 'option', propertyId: 'status', optionIds: ['done'] };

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
}

function shown({
  cards = CARDS,
  properties = [STATUS, OWNER, DUE, TAGS],
  doneWhen = RULE,
  groupBy = 'status',
}: Shown = {}) {
  const people: Record<string, object> = { ada: { id: 'ada', username: 'ada', displayName: '' } };
  const board = {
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
  } as unknown as BoardStore;
  const view = {
    id: 'view-1',
    title: 'Table',
    fields: { groupBy, filter: { operation: 'and', filters: [] } },
  } as unknown as BoardView;
  const onOpenCard = vi.fn();
  render(BoardInsightsDialog, {
    open: true,
    board: board,
    view,
    viewCards: cards,
    onOpenCard,
  });
  return { onOpenCard };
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
    expect(screen.getByTestId('insights-risk-by-status')).toHaveTextContent(/: 1$/);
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

  it('come with how much is done, named for what it is read by', () => {
    const completed: PropertyTemplate = { id: 'on', name: 'Completed', type: 'date', options: [] };
    const flow = () =>
      [...screen.getByTestId('insights-flow').children].map((one) =>
        [...one.children].map((part) => part.textContent.trim()),
      );
    shown();
    expect(flow()).toEqual([
      ['Completion rate', '25%', '1 of 4'],
      ['Done cards changed in the last 7 days', '1'],
      ['Done cards changed in the last 30 days', '1'],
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
    expect(pressed()).toEqual(['insights-scope-view', 'insights-chart-bar']);
    await fireEvent.click(screen.getByTestId('insights-scope-all'));
    await fireEvent.click(screen.getByTestId('insights-chart-donut'));
    expect(pressed()).toEqual(['insights-scope-all', 'insights-chart-donut']);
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
