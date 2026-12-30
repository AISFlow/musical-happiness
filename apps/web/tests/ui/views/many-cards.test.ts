/**
 * Views of 5,000 cards: what each draws is exactly what is near sight, and a
 * scroll, a selection or a change to one card makes anew only what it touches.
 * What was not made anew is told by its being the same object; no time is measured.
 */
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { ArrowLine } from '$lib/features/views/gantt/arrow-lines.ts';
import { ChartWindow, type WindowSource } from '$lib/features/views/gantt/chart-window.svelte.ts';
import { arrowsNear, BLOCK, chartPieces } from '$lib/features/views/gantt/chart-window.ts';
import type { Bar } from '$lib/logic/gantt.ts';

import { watched } from '../../state/watched.svelte.ts';

import { fakeFrames, fakeResizeObservers, scrollingBox } from './window-fakes.ts';

const MANY = 5000;
const ids = Array.from({ length: MANY }, (_, at) => `c${String(at)}`);

beforeEach(() => {
  fakeFrames();
  fakeResizeObservers();
});
afterEach(() => {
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
    // Neither of its bars is near, and its way passes between them.
    const long = arrow('c0', 'c4999');
    expect(arrowsNear([long], bars, down, { from: 50, to: 60 }, [])).toEqual([long]);
  });

  it('makes nothing anew until half a screen is scrolled, and keeps the row of the focus', () => {
    const lines = ids.map((id) => ({ kind: 'card', id }));
    const blocks = Array.from({ length: MANY / BLOCK }, (_, at) =>
      lines.slice(at * BLOCK, (at + 1) * BLOCK),
    );
    const chart = { arrows, bars, blocks, lines } as unknown as ReturnType<WindowSource['chart']>;
    const win = new ChartWindow({
      chart: () => chart,
      pins: () => [],
      keptArrows: () => [],
      room: () => 800,
      rem: () => 10,
    });
    const box = scrollingBox(450, MANY * 22.5);
    box.innerHTML = '<div data-row="c1"><button></button></div>';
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
