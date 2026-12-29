/**
 * What a reader judges the plan of a Gantt chart with (features/views/gantt/PlanTools.svelte):
 * the critical path, a baseline kept on the device, the zooms by name, and the chart as a file.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import Gantt from '$lib/features/views/gantt/Gantt.svelte';
import { relationLink, type PropertyValue } from '$lib/logic/wire.ts';
import * as save from '$lib/save.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { VIEW_READER } from '$lib/state/view-looks.ts';

import { openFirstBoard, setup } from '../../state/support.ts';
import { cardCalled, PLAN, viewCalled } from './plan-seed.ts';

const BETA = '=1+1 | Beta';

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'], now: Date.UTC(2026, 11, 16, 9, 30) });
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(600);
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const set = (board: BoardStore, title: string, property: string, value: PropertyValue) => {
  const template = board.board?.cardProperties.find(({ name }) => name === property);
  return board.setCardProperty(cardCalled(board, title).id, template?.id ?? '', value);
};
const show = async (board: BoardStore, title = 'Gantt'): Promise<void> => {
  cleanup();
  const view = viewCalled(board, title);
  render(Gantt, {
    props: { board, view, cards: board.cards, cardHref: (id: string) => id, onOpenCard: vi.fn() },
  });
  await screen.findByTestId('gantt-scroller');
};
/** The plan with Gamma after both others: only Alpha, the longer of them, holds it. */
async function open(): Promise<BoardStore> {
  const { board } = await openFirstBoard(setup([PLAN]));
  localStorage.setItem(VIEW_READER, board.workspace.me?.id ?? '');
  const before = ['Alpha', BETA].map((title) => relationLink(cardCalled(board, title).id));
  await set(board, 'Gamma', 'After', before);
  await show(board);
  return board;
}
const bar = (title: string): HTMLElement => {
  const found = [...document.querySelectorAll<HTMLElement>('[data-bar]')];
  const named = found.find((each) => each.title.includes(title));
  if (!named) throw new Error(`no bar "${title}"`);
  return named;
};
const said = (): string[] =>
  [...screen.getByTestId('gantt-plan').querySelectorAll('span')].map((part) => part.textContent);
/** Opens the menu of a tool and presses one of its actions. */
const choose = async (tool: string, action: string): Promise<void> => {
  await fireEvent.click(screen.getByTestId(tool));
  const item = await vi.waitFor(() => {
    const found = document.querySelector(`[data-action="${action}"]`);
    if (!found) throw new Error(`no action "${action}"`);
    return found;
  });
  await fireEvent.click(item);
};

describe('the critical path', () => {
  it('is marked on the bars and the arrows, and said, only once it is asked for', async () => {
    await open();
    const toggle = screen.getByRole('button', { name: 'Critical path' });
    expect(toggle).toHaveAttribute('aria-pressed', 'false');
    expect(document.querySelectorAll('[data-critical]')).toHaveLength(0);
    expect(said()).toEqual([]);

    await fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-pressed', 'true');
    expect(['Alpha', BETA, 'Gamma'].map((title) => bar(title).dataset.critical)).toEqual([
      'true',
      'false',
      'true',
    ]);
    expect(document.querySelectorAll('[data-arrow][data-critical]')).toHaveLength(1);
    expect(bar('Alpha')).toHaveAccessibleName(/On the critical path\.$/);
    expect(bar(BETA)).toHaveAccessibleName(/Slack: 2 d\.$/);
    expect(said()).toEqual(['Critical cards: 2', 'Span: 38 d']);
  });
});

describe('the baseline', () => {
  it('shows where a moved card was and how far it slipped, again on the next visit, until cleared', async () => {
    const board = await open();
    await choose('gantt-baseline', 'baseline-take');
    expect(said()).toEqual(['Baseline of December 16', 'No end date has moved']);
    expect(document.querySelectorAll('[data-baseline]')).toHaveLength(0);

    await set(board, 'Alpha', 'Due', { from: '2026-12-15', to: '2026-12-21' });
    await set(board, BETA, 'Due', { from: '2026-12-14' });
    await show(board);
    expect(document.querySelectorAll('[data-baseline]')).toHaveLength(2);
    expect(bar('Alpha').title).toMatch(/Later than the baseline: \+3 d\.$/);
    expect(bar(BETA).title).toMatch(/Earlier than the baseline: -2 d\.$/);
    expect(said()).toEqual([
      'Baseline of December 16',
      'Later: 1, up to +3 d',
      'Earlier: 1, up to -2 d',
    ]);

    await choose('gantt-baseline', 'baseline-clear');
    expect(said()).toEqual([]);
    await show(board);
    expect(document.querySelectorAll('[data-baseline]')).toHaveLength(0);
  });

  it('lasts for the visit where the device keeps nothing', async () => {
    const board = await open();
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    await choose('gantt-baseline', 'baseline-take');
    await show(board);
    expect(said().at(-1)).toBe('Kept for this visit only');
    await choose('gantt-baseline', 'baseline-clear');
  });
});

describe('the zooms by name', () => {
  it('go to quarters without the view being told, and back to one it stores', async () => {
    const board = await open();
    const write = vi.spyOn(board, 'setViewFields');
    const presets = within(screen.getByRole('group', { name: 'Zoom to' }));
    await fireEvent.click(presets.getByRole('button', { name: 'Quarter' }));
    expect(screen.getByTestId('gantt')).toHaveAttribute('data-zoom', 'quarter');
    expect(write).not.toHaveBeenCalled();

    await fireEvent.click(presets.getByRole('button', { name: 'Month' }));
    expect(write).toHaveBeenCalledExactlyOnceWith(
      viewCalled(board, 'Gantt').id,
      { ganttZoom: 'month' },
      'ganttZoom',
    );
    await show(board);
    expect(screen.getByTestId('gantt')).toHaveAttribute('data-zoom', 'month');
  });
});

describe('the chart as a file', () => {
  it('has a row for each card shown, with its slack, and cannot be saved without one', async () => {
    const saved = vi.spyOn(save, 'saveBlob').mockImplementation(() => undefined);
    const board = await open();
    await choose('gantt-export', 'export-csv');
    const [blob, name] = saved.mock.lastCall ?? [];
    expect(name).toBe('Plan - Gantt.csv');
    expect((await blob?.text())?.split('\r\n').slice(1, 4)).toEqual([
      '"Alpha","2026-12-14","2026-12-18",5,"No","Yes",0,',
      `"'=1+1 | Beta","2026-12-16","2026-12-16",1,"Yes","No",2,`,
      '"Gamma","2027-01-20","2027-01-20",1,"Yes","Yes",0,',
    ]);

    for (const title of ['Alpha', BETA, 'Gamma']) await set(board, title, 'Due', '');
    await show(board);
    expect(screen.getByTestId('gantt-export')).toBeDisabled();
  });
});
