/**
 * The aging of the open cards in the insights dialog: counted from the last
 * edit or from the making of a card, a band or the stale cards of a group
 * listed, the view narrowed to a group where it can be, and what
 * the section says written under the chart that is saved.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import BoardInsightsDialog from '$lib/features/board-insights/BoardInsightsDialog.svelte';
import { textWidth } from '$lib/features/board-insights/insights-chart.ts';
import type { InsightsCard } from '$lib/features/board-insights/insights-math.ts';
import { standaloneSvg } from '$lib/features/board-insights/insights-svg.ts';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type { BoardView } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { card, STATUS } from '../../logic/board-insights/fixtures.ts';

const DAY = 86_400_000;
const NOW = Date.UTC(2026, 11, 16, 3);
const aged = (id: string, status: string, edited: number, created: number): InsightsCard => ({
  ...card(id, { status }),
  updatedAt: NOW - edited * DAY,
  createdAt: NOW - created * DAY,
});
const CARDS = [
  aged('Fresh', 'planned', 1, 50),
  aged('Stuck', 'review', 20, 20),
  aged('Stuck longer', 'review', 40, 41),
  aged('Finished', 'done', 90, 90),
];

function shown({ canEdit = true, cards = CARDS, viewCards = CARDS } = {}) {
  const setViewFields = vi.fn(() => Promise.resolve());
  const board = {
    boardId: 'board-1',
    workspace: {
      locale: 'en-US',
      regional: { timeZone: 'Asia/Seoul', weekStart: 1 },
      user: () => undefined,
    },
    board: {
      ...{ title: 'Launch', cardProperties: [STATUS] },
      doneWhen: { kind: 'option', propertyId: 'status', optionIds: ['done'] },
    },
    realCards: cards,
    cardsById: new Map(cards.map((one) => [one.id, one])),
    ...{ canEdit, setViewFields },
  } as unknown as BoardStore;
  const view = {
    ...{ id: 'view-1', title: 'Table' },
    fields: { groupBy: 'status', filter: { operation: 'and', filters: [] } },
  } as unknown as BoardView;
  render(BoardInsightsDialog, { open: true, board, view, viewCards, onOpenCard: vi.fn() });
  return { setViewFields };
}

const aging = () => within(screen.getByTestId('insights-aging'));
const spread = (): (string | null)[] =>
  [...aging().getByTestId('insights-aging-spread').querySelectorAll('dd')].map(
    (one) => one.textContent,
  );
const band = (name: RegExp) =>
  within(aging().getByTestId('insights-aging-bars')).getByRole('button', { name });
const listed = (): (string | undefined)[] =>
  within(aging().getByTestId('insights-drill'))
    .getAllByRole('listitem')
    .map((one) => one.textContent.trim());

beforeEach(() => {
  vi.spyOn(Date, 'now').mockReturnValue(NOW);
  // The bars are drawn at the width of their box, which has none here.
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(600);
});
afterEach(() => {
  cleanup();
  releaseOverlayEntries();
  vi.restoreAllMocks();
});

describe('the bands', () => {
  it('count from the last edit, or from the making once that is chosen', async () => {
    shown();
    expect(spread()).toEqual(['20 days', '34 days']);
    expect(aging().getByTestId('insights-aging-done')).toHaveTextContent('Done cards left out: 1');
    expect(band(/^Under 3 days: 1/)).toBeVisible();

    await fireEvent.click(band(/^Over 30 days: 1/));
    // Pressed again, the measure chosen already changes nothing.
    await fireEvent.click(aging().getByTestId('insights-aging-edited'));
    expect(listed()).toEqual([expect.stringContaining('Stuck longer')]);
    // What was listed is of the other measure: it is put away.
    await fireEvent.click(aging().getByTestId('insights-aging-created'));
    expect(aging().queryByTestId('insights-drill')).toBeNull();
    expect(aging().getByTestId('insights-aging-created')).toHaveAttribute('aria-pressed', 'true');
    expect(spread()).toEqual(['41 days', '47.3 days']);
    await fireEvent.click(band(/^Over 30 days: 2/));
    expect(listed().map((text) => text?.slice(0, 5))).toEqual(['Fresh', 'Stuck']);
  });
});

describe('the groups', () => {
  const row = (key: string): HTMLElement => {
    const found = aging()
      .getByTestId('insights-aging-groups')
      .querySelector<HTMLElement>(`[data-group="${key}"]`);
    if (!found) throw new Error(`no group ${key}`);
    return found;
  };

  it('name the bottleneck and list its stale cards, the longest waiting first', async () => {
    shown();
    expect(within(row('review')).getByTestId('insights-bottleneck')).toHaveTextContent(
      'Bottleneck',
    );
    expect(within(row('planned')).queryByTestId('insights-bottleneck')).toBeNull();
    const stale = within(row('review')).getByRole('button', {
      name: '“In review” over 14 days: 2',
    });
    await fireEvent.click(stale);
    expect(stale).toHaveAttribute('aria-pressed', 'true');
    expect(listed().map((text) => text?.startsWith('Stuck longer'))).toEqual([true, false]);
    // They are the same by either measure: the list stays as the bands change theirs.
    await fireEvent.click(aging().getByTestId('insights-aging-created'));
    expect(listed()).toHaveLength(2);
    // No filter of a view says how old a card is: the list offers none.
    expect(aging().queryByTestId('insights-drill-filter')).toBeNull();
  });

  it('narrow the view to one of them, and close', async () => {
    const { setViewFields } = shown();
    await fireEvent.click(
      within(row('review')).getByRole('button', { name: 'Filter the view to “In review”' }),
    );
    expect(setViewFields).toHaveBeenCalledExactlyOnceWith(
      'view-1',
      {
        filter: {
          operation: 'and',
          filters: [{ propertyId: 'status', condition: 'includes', values: ['review'] }],
        },
      },
      'filter',
    );
    await waitFor(() => {
      expect(screen.queryByTestId('board-insights')).toBeNull();
    });
  });

  it('do not, for a reader who cannot edit', () => {
    shown({ canEdit: false });
    expect(within(row('review')).getByTestId('insights-aging-stale')).toBeVisible();
    expect(aging().queryByTestId('insights-aging-filter')).toBeNull();
  });

  it('do not, where the view hides a card of the group', async () => {
    shown({ viewCards: CARDS.filter((one) => one.id !== 'Stuck') });
    await fireEvent.click(screen.getByTestId('insights-scope-all'));
    expect(within(row('planned')).getByTestId('insights-aging-filter')).toBeVisible();
    expect(within(row('review')).queryByTestId('insights-aging-filter')).toBeNull();
  });
});

it('is not drawn where no card is open', () => {
  const cards = [aged('Finished', 'done', 9, 9)];
  shown({ cards, viewCards: cards });
  expect(screen.getByTestId('insights-kpis')).toBeVisible();
  expect(screen.queryByTestId('insights-aging')).toBeNull();
});

it('writes the caption under the saved chart, and whole in its description', () => {
  document.body.innerHTML =
    '<svg viewBox="0 0 120 40" width="120" height="40"><text x="0" y="9">3</text></svg>';
  const svg = document.querySelector('svg');
  if (!svg) throw new Error('no chart');
  const long = 'Since last edit: median 20 days, 85th percentile 34 days';
  // A name of 48 letters and not one space, with characters XML has no way to write.
  const name = '가나다라마바사아'.repeat(6);
  const text = standaloneSvg(svg, {
    ...{ title: 'Aging', background: '#ffffff', caption: [long, `\u0000${name}\u0007\u000b`] },
    resolve: () => ({ fill: '#111111', 'font-size': '12px' }),
  });
  const saved = new DOMParser().parseFromString(text, 'image/svg+xml');
  expect(saved.querySelector('desc')?.textContent).toBe(`${long}\n${name}`);
  const lines = [...saved.querySelectorAll('text')].slice(1);
  // Broken between words, or in one, with nothing of it cut, and the drawing grown by its lines.
  const said = lines.map((line) => line.textContent);
  const words = said.filter((line) => !name.includes(line));
  expect(words.length).toBeGreaterThan(2);
  expect(words.join(' ')).toBe(long);
  expect(said.slice(words.length).join('')).toBe(name);
  expect(Math.max(...said.map((line) => textWidth(line)))).toBeLessThanOrEqual(120);
  expect(lines[0]?.getAttribute('fill')).toBe('#111111');
  const height = 40 + 8 + lines.length * 20;
  expect(saved.documentElement.getAttribute('viewBox')).toBe(`0 0 120 ${String(height)}`);
});
