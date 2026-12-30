/**
 * Views of 5,000 cards: what each draws is exactly what is near sight, and a
 * scroll, a selection or a change to one card makes anew only what it touches.
 * What was not made anew is told by its being the same object; no time is measured.
 */
import { cleanup, fireEvent, render } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { CanvasState, type CanvasSource } from '$lib/features/canvas/canvas-state.svelte.ts';
import { Whiteboard } from '$lib/features/canvas/whiteboard.svelte.ts';
import {
  cardsBetween,
  drawnRuns,
  piecesOf,
  topsOf,
} from '$lib/features/views/kanban/column-window.ts';
import { Selection } from '$lib/features/views/selection.svelte.ts';
import type { RowList } from '$lib/features/views/table/row-lists.ts';
import { TableWindow } from '$lib/features/views/table/table-window.svelte.ts';
import type { ArrowLine } from '$lib/features/views/gantt/arrow-lines.ts';
import { ChartWindow, type WindowSource } from '$lib/features/views/gantt/chart-window.svelte.ts';
import {
  arrowsNear,
  BLOCK,
  chartPieces,
  type Band,
} from '$lib/features/views/gantt/chart-window.ts';
import type { Bar } from '$lib/logic/gantt.ts';
import { getVisibleAndHiddenGroups } from '$lib/logic/group.ts';
import { keptList } from '$lib/logic/kept-list.ts';
import { newEdgeName } from '$lib/logic/canvas-items.ts';
import { relationLink } from '$lib/logic/relations.ts';
import { createCard, type Card } from '$lib/logic/wire.ts';

import { openFirstBoard, setup } from '../../state/support.ts';
import { watched } from '../../state/watched.svelte.ts';
import KanbanHarness from '../kanban/KanbanHarness.svelte';

import { PLAN, viewCalled } from './plan-seed.ts';

import {
  FakeResizeObserver,
  fakeFrames,
  fakeResizeObservers,
  placed,
  scrollingBox,
  type Frames,
} from './window-fakes.ts';

const MANY = 5000;
const ids = Array.from({ length: MANY }, (_, at) => `c${String(at)}`);

/** Card `at`, which comes after the one before it. */
function cardAt(id: string, at: number): Card {
  const before = ids[at - 1];
  const properties = before === undefined ? {} : { after: [relationLink(before)] };
  return createCard({ id, title: id, type: 'card', fields: { properties } } as never);
}

/** The names of what is another object than it was. */
function madeAnew<One extends { id: string }>(was: readonly One[], is: readonly One[]): string[] {
  expect(is).toHaveLength(was.length);
  return is.filter((one, at) => one !== was[at]).map((one) => one.id);
}

let frames: Frames;
beforeEach(() => {
  frames = fakeFrames();
  fakeResizeObservers();
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('a chart of 5,000 rows', () => {
  /** A bar a row, one rem further each, and an arrow from each to the next but one. */
  const bars = new Map(ids.map((id, row): [string, Bar] => [id, bar(id, row)]));
  function bar(id: string, row: number): Bar {
    return { id, row, x: row, width: 1, fromBefore: false, toAfter: false };
  }
  const arrow = (from: string, to: string) => ({ key: `${from}>${to}`, from, to }) as ArrowLine;
  const arrows = ids.slice(2).map((id, at) => arrow(ids[at] ?? '', id));
  const everywhere = { from: 0, to: MANY };

  it('draws the blocks the band reaches and those of the pins, and is as high as all its rows', () => {
    expect(chartPieces(MANY, { from: 2485, to: 2501 }, [-1, 4, 3999])).toEqual([
      { kind: 'blank', key: 'start', rows: 0 },
      { kind: 'block', at: 0 },
      { kind: 'blank', key: 'before:248', rows: 2470 },
      { kind: 'block', at: 248 },
      { kind: 'block', at: 249 },
      { kind: 'block', at: 250 },
      { kind: 'blank', key: 'before:399', rows: 1480 },
      { kind: 'block', at: 399 },
      { kind: 'blank', key: 'end', rows: 1000 },
    ]);
    for (let from = -40; from < MANY; from += 333) {
      const pieces = chartPieces(MANY - 3, { from, to: from + 60 }, []);
      const blank = pieces.reduce((sum, one) => sum + (one.kind === 'blank' ? one.rows : 0), 0);
      const blocks = pieces.flatMap((one) => (one.kind === 'block' ? [one.at] : []));
      expect(blocks.length).toBeLessThanOrEqual(60 / BLOCK + 1);
      const drawn = blocks.reduce((sum, at) => sum + Math.min(BLOCK, MANY - 3 - at * BLOCK), 0);
      expect(blank + drawn).toBe(MANY - 3);
    }
  });

  it('draws the arrows that pass what is near sight, and those kept', () => {
    const keys = (found: ArrowLine[]) => found.map((one) => one.key);
    const down = { from: 100, to: 102 };
    expect(keys(arrowsNear(arrows, bars, down, everywhere, []))).toEqual([
      'c98>c100',
      'c99>c101',
      'c100>c102',
      'c101>c103',
    ]);
    // Off the days in sight there is none, but the one the Tab key stops on.
    const across = { from: 3000, to: 3100 };
    expect(keys(arrowsNear(arrows, bars, down, across, ['c0>c2', undefined]))).toEqual(['c0>c2']);
    // Neither bar is near: it goes down beside the first, then across the row of the last. The
    // days between the two that it only goes around have nothing of it.
    const long = arrow('c0', 'c4999');
    const passes = (rows: Band, days: Band) => arrowsNear([long], bars, rows, days, []).length > 0;
    expect(passes(down, { from: 0, to: 10 })).toBe(true);
    expect(passes({ from: 4990, to: MANY }, across)).toBe(true);
    expect(passes(down, across)).toBe(false);
  });

  it('makes nothing anew until half a screen is scrolled, and keeps the row of the focus', () => {
    const lines = ids.map((id) => ({ kind: 'card', id }));
    const blocks = Array.from({ length: MANY / BLOCK }, (_, at) =>
      lines.slice(at * BLOCK, (at + 1) * BLOCK),
    );
    const chart = { arrows, bars, blocks, lines } as unknown as ReturnType<WindowSource['chart']>;
    let room = 100;
    const win = new ChartWindow({
      chart: () => chart,
      pins: () => [],
      keptArrows: () => [],
      room: () => room,
      rem: () => 10,
    });
    const box = scrollingBox(450, MANY * 22.5);
    box.innerHTML = '<div data-gantt-corner></div><div data-row="c1"><button></button></div>';
    const detach = win.attach(box);
    const made: unknown[] = [];
    const stop = watched(() => {
      made.push([win.pieces, win.arrows]);
    });
    const scrollTo = (row: number): number[] => {
      box.scrollTop = row * 22.5;
      box.dispatchEvent(new Event('scroll'));
      flushSync();
      return win.pieces.flatMap((piece) => (piece.kind === 'block' ? [piece.at] : []));
    };
    // The column of titles gives the days more room: their arrows come without a scroll.
    const titles = box.querySelector('[data-gantt-corner]') ?? box;
    const drawsFarther = () => win.arrows.some(({ key }) => key === 'c2030>c2032');
    box.scrollLeft = 20_000;
    scrollTo(2010);
    expect([win.arrows.length > 0, drawsFarther()]).toEqual([true, false]);
    room = 800;
    FakeResizeObserver.of(titles).resize([titles, 10]);
    frames.run();
    expect(drawsFarther()).toBe(true);
    scrollTo(0);
    // 20 rows are in sight, and drawn with a screen on either side.
    expect(scrollTo(2000)).toEqual([198, 199, 200, 201, 202, 203]);
    expect(win.arrows.length).toBeLessThan(70);
    const before = made.length;
    for (let row = 2000; row < 2010; row += 0.5) scrollTo(row);
    expect(made).toHaveLength(before);
    expect(scrollTo(2011)).toEqual([199, 200, 201, 202, 203, 204, 205]);
    expect(made).toHaveLength(before + 1);

    box.querySelector('button')?.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    expect(scrollTo(4000)[0]).toBe(0);
    // Paper does not scroll: every row is on it.
    window.dispatchEvent(new Event('beforeprint'));
    expect([win.windowed, win.pieces.length, win.arrows]).toEqual([false, MANY / BLOCK, arrows]);
    window.dispatchEvent(new Event('afterprint'));
    expect(win.windowed).toBe(true);
    stop();
    detach();
  });
});

describe('a canvas of 5,000 cards', () => {
  it('makes anew only the node selected or moved, and the lines to it', () => {
    const cards = ids.map(cardAt);
    const property = { id: 'after', name: 'After', type: 'relation', options: [] };
    const drawnByHand = newEdgeName();
    const source = {
      board: { workspace: {}, realCards: cards, board: { cardProperties: [property] } },
      view: {
        id: 'v',
        fields: {
          canvasPositions: { c7: { x: 5000, y: 0 } },
          canvasEdges: { [drawnByHand]: { from: 'c200', to: 'c300' } },
        },
      },
      cards,
    } as unknown as CanvasSource;
    const canvas = new CanvasState(() => source);
    const use = { writes: true, reached: true };
    const whiteboard = new Whiteboard(
      canvas,
      () => cards,
      () => use,
      'uid',
    );
    let drawn = { nodes: whiteboard.nodes, edges: whiteboard.edges };
    let draws = 0;
    const stop = watched(() => {
      drawn = { nodes: whiteboard.nodes, edges: whiteboard.edges };
      draws += 1;
    });
    const after = (change: () => void): [string[], string[]] => {
      const was = drawn;
      change();
      flushSync();
      return [madeAnew(was.nodes, drawn.nodes), madeAnew(was.edges, drawn.edges)];
    };
    expect(drawn.edges).toHaveLength(MANY);
    expect(after(() => whiteboard.selected.add('c100'))).toEqual([['c100'], []]);
    // A step of a drag: the card, and the lines that come to it and leave it.
    const drag = () => {
      canvas.preview('c100', { x: 9, y: 9 });
    };
    expect(after(drag)).toEqual([['c100'], ['c99>c100', 'c100>c101']]);
    // A plane that moves or is zoomed asks for nothing at all.
    const before = draws;
    after(() => {
      canvas.look({ x: 40, y: -300, zoom: 0.5 });
    });
    expect(draws).toBe(before);
    stop();
  });
});

describe('a table of 5,000 rows', () => {
  const tableOf = (rows: readonly { card: { id: string } }[]): TableWindow => {
    const lists = [{ id: 'rows', rows, collapsed: false }] as unknown as RowList[];
    return new TableWindow({
      lists: () => lists,
      canAddTo: () => true,
      looseAdd: () => false,
      opened: () => undefined,
      pins: () => ['c4000'],
      dragged: () => [],
    });
  };

  it('reads its rows once however far it scrolls, and draws those near sight', () => {
    const read = vi.fn((id: string) => id);
    const rows = ids.map((id) => ({
      card: {
        get id() {
          return read(id);
        },
      },
    }));
    const table = tableOf(rows);
    const box = scrollingBox(800, MANY * 37);
    const detach = table.attach(box);
    let { layout } = table;
    const stop = watched(() => {
      layout = table.layout;
    });
    const readOnce = read.mock.calls.length;
    for (let top = 0; top < 150_000; top += 7000) {
      box.scrollTop = top;
      box.dispatchEvent(new Event('scroll'));
      flushSync();
      const pieces = layout.lists[0]?.pieces ?? [];
      const drawn = pieces.flatMap((piece) => (piece.kind === 'row' ? [piece.index] : []));
      expect(drawn).toEqual(expect.arrayContaining([Math.ceil(top / 37), 4000]));
      expect(drawn.length).toBeLessThan((3 * 800) / 37 + 10);
      const left = pieces.reduce(
        (sum, piece) => sum + (piece.kind === 'blank' ? piece.rows : 0),
        0,
      );
      expect(left + drawn.length).toBe(MANY);
    }
    expect(read.mock.calls.length).toBe(readOnce);
    stop();
    detach?.();
  });

  it('of another shape lays its rows out at once, though the lowest of them is as low', async () => {
    const table = tableOf(ids.map((id) => ({ card: { id } })));
    const detach = table.attach(scrollingBox(800, MANY * 40));
    let grown = 40;
    for (const at of [0, 1, 2, 3]) {
      const row = placed(at * 40);
      row.getBoundingClientRect = () => new DOMRect(0, 0, 0, at === 3 ? grown : 40);
      table.measure(`c${String(at)}`)?.(row);
    }
    const lastNear = (): unknown =>
      table.layout.lists[0]?.pieces.findLast((one) => one.kind === 'row' && one.index < 3000);
    await table.reshape();
    expect(lastNear()).toMatchObject({ index: 38 });
    grown = 200;
    await table.reshape();
    expect(lastNear()).toMatchObject({ index: 34 });
    detach?.();
  });

  it('looks a card up in the view for each press without going through the view again', () => {
    const shown = vi.fn(() => ids);
    const selection = new Selection(shown);
    const stop = watched(() => selection.ids);
    for (const id of ids.slice(100, 120)) {
      selection.toggle(id);
      flushSync();
    }
    expect(selection.ids).toEqual(ids.slice(100, 120));
    expect(shown).toHaveBeenCalledTimes(1);
    stop();
  });
});

describe('a board of 5,000 cards', () => {
  const options = ['todo', 'doing', 'done'].map((id) => ({ id, label: id, color: 'gray' }));
  const status = { id: 'status', name: 'Status', type: 'select', options } as never;
  const at = (id: string, column: string): Card =>
    createCard({ id, type: 'card', fields: { properties: { status: column } } } as never);
  const cards = ids.map((id, place) => at(id, options[place % 3]?.id ?? ''));

  it('gives every column but those of the card changed the list it had', () => {
    let board = cards;
    const columns = options.map(({ id }) =>
      keptList(() => {
        const { visible } = getVisibleAndHiddenGroups(board, [], [], status, () => '');
        return visible.find((group) => group.option.id === id)?.cards ?? [];
      }),
    );
    const before = columns.map((column) => column());
    board = cards.map((card) => (card.id === 'c3' ? { ...card, title: 'Changed' } : card));
    const after = columns.map((column) => column());
    expect(after.map((list, column) => list === before[column])).toEqual([false, true, true]);
    expect(after[0]?.[1]?.title).toBe('Changed');
  });

  it('goes on watching the box of a column as it scrolls, and does not begin again', async () => {
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(400);
    const [first] = PLAN.cards;
    const many = ids.slice(0, 200).map((id) => ({ ...first, id }) as (typeof PLAN.cards)[number]);
    const { board: store } = await openFirstBoard(setup([{ ...PLAN, cards: many }]));
    render(KanbanHarness, { props: { board: store, viewId: viewCalled(store, 'Board').id } });
    const box = document.querySelector('[data-column-cards="todo"]') ?? document.body;
    const drawn = () => [...box.querySelectorAll('[data-card]')].at(-1)?.getAttribute('data-card');
    const before = [FakeResizeObserver.made.length, drawn()];
    box.scrollTop = 9000;
    await fireEvent.scroll(box);
    expect(FakeResizeObserver.made).toHaveLength(Number(before[0]));
    expect(drawn()).not.toBe(before[1]);
  });

  it('draws of a column the cards that reach the band, and stands for every other', () => {
    const heights = cards.map(() => 92);
    const inSight = cardsBetween(topsOf(heights), 200_000, 202_400);
    const pieces = piecesOf(cards, [], -1, drawnRuns(MANY, inSight, [7]), heights);
    const drawn = pieces.flatMap((piece) => (piece.kind === 'card' ? [piece.card.id] : []));
    expect(drawn).toEqual([...ids.slice(4, 11), ...ids.slice(2000, 2024)]);
    const left = pieces.reduce((sum, piece) => sum + (piece.kind === 'blank' ? piece.cards : 0), 0);
    expect(left + drawn.length).toBe(MANY);
  });
});
