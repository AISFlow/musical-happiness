import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { WindowHeights } from '$lib/features/views/window-heights.ts';

import { watched } from '../../state/watched.svelte.ts';

import {
  fakeFrames,
  fakeResizeObservers,
  FakeResizeObserver,
  placed,
  scrollingBox,
  type Frames,
} from './window-fakes.ts';

const GUESS = 40;

describe('the heights of the rows of a window', () => {
  let frames: Frames;
  beforeEach(() => {
    frames = fakeFrames();
    fakeResizeObservers();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('tells whoever reads them now of new heights in the observer, and the window a frame later', () => {
    const heights = new WindowHeights(() => GUESS);
    const box = scrollingBox(400, 4000);
    const unwatch = heights.watch(box);
    const a = placed(500);
    heights.measure(a, 'a');
    const now: (number | undefined)[] = [];
    const later: (number | undefined)[] = [];
    const stopNow = watched(() => {
      now.push(heights.readerNow()('a'));
    });
    const stopLater = watched(() => {
      later.push(heights.reader()('a'));
    });

    FakeResizeObserver.of(a).resize([a, 50]);
    flushSync();
    expect(now).toEqual([undefined, 50]);
    expect(later).toEqual([undefined]);
    frames.run();
    flushSync();
    expect(later).toEqual([undefined, 50]);
    expect(now).toEqual([undefined, 50]);
    stopNow();
    stopLater();
    unwatch();
  });

  it('tells whoever reads them of new heights a frame later, once for every row of the frame', () => {
    const heights = new WindowHeights(() => GUESS);
    const box = scrollingBox(400, 4000);
    const unwatch = heights.watch(box);
    const [a, b] = [placed(500), placed(540)];
    heights.measure(a, 'a');
    heights.measure(b, 'b');
    const seen: (number | undefined)[][] = [];
    const stop = watched(() => {
      const read = heights.reader();
      seen.push([read('a'), read('b')]);
    });
    expect(seen).toEqual([[undefined, undefined]]);

    FakeResizeObserver.of(a).resize([a, 50], [b, 60]);
    flushSync();
    expect(seen).toHaveLength(1);
    expect(frames.waiting()).toBe(1);
    frames.run();
    flushSync();
    expect(seen).toEqual([
      [undefined, undefined],
      [50, 60],
    ]);

    // As high as it was: nothing to tell.
    FakeResizeObserver.of(a).resize([a, 50.2]);
    expect(frames.waiting()).toBe(0);
    stop();
    unwatch();
  });

  it('scrolls the box by as much as a row above what is in sight grew, and only for those', () => {
    const afterShift = vi.fn();
    const heights = new WindowHeights(() => GUESS, afterShift);
    const box = scrollingBox(400, 4000);
    box.scrollTop = 1000;
    const unwatch = heights.watch(box);
    const [above, below] = [placed(200), placed(1200)];
    heights.measure(above, 'above');
    heights.measure(below, 'below');

    FakeResizeObserver.of(above).resize([above, 70], [below, 90]);
    expect(box.scrollTop).toBe(1030);
    expect(afterShift).toHaveBeenCalledOnce();
    FakeResizeObserver.of(below).resize([below, 20]);
    expect(box.scrollTop).toBe(1030);
    expect(afterShift).toHaveBeenCalledOnce();
    unwatch();
  });

  it('takes a row not measured yet to be as high as its own guess, or as it first measures', () => {
    // A column of a board guesses each card from its face; a card without a guess moves nothing.
    const guesses = new Map([['tall', 200]]);
    const heights = new WindowHeights((key) => guesses.get(key));
    const box = scrollingBox(400, 4000);
    box.scrollTop = 1000;
    const unwatch = heights.watch(box);
    const [tall, unknown] = [placed(100), placed(300)];
    heights.measure(tall, 'tall');
    heights.measure(unknown, 'unknown');

    FakeResizeObserver.of(tall).resize([tall, 150], [unknown, 90]);
    expect(box.scrollTop).toBe(950);
    expect(heights.reader()('unknown')).toBe(90);
    FakeResizeObserver.of(unknown).resize([unknown, 100]);
    expect(box.scrollTop).toBe(960);
    unwatch();
  });

  it('owes the next scroll what a box that scrolls by whole pixels could not take', () => {
    const heights = new WindowHeights(() => GUESS);
    const box = scrollingBox(400, 4000, true);
    box.scrollTop = 100;
    const unwatch = heights.watch(box);
    const row = placed(0);
    heights.measure(row, 'row');

    FakeResizeObserver.of(row).resize([row, 50.6]);
    // 110.6 to the nearer whole pixel.
    expect(box.scrollTop).toBe(111);
    FakeResizeObserver.of(row).resize([row, 51.4]);
    FakeResizeObserver.of(row).resize([row, 52]);
    // 12 pixels in all, none lost.
    expect(box.scrollTop).toBe(112);
    unwatch();
  });

  it('puts a reader back where they were held when a browser moved them as other rows were drawn', () => {
    const heights = new WindowHeights(() => GUESS);
    const box = scrollingBox(400, 4000);
    const unwatch = heights.watch(box);
    box.scrollTop = 3600;
    heights.hold(3600);
    // As WebKit does, laying out rows it has not seen yet once those before them are gone.
    box.scrollTop = 2400;
    const first = placed(3700);
    heights.measure(first, 'a');
    expect(box.scrollTop).toBe(3600);

    // Once only: a reader who went elsewhere since is left there.
    box.scrollTop = 1000;
    heights.measure(placed(1100), 'b');
    expect(box.scrollTop).toBe(1000);

    // Held for rows that are laid out before they are measured anew: not held any more.
    heights.hold(1000);
    FakeResizeObserver.of(first).resize([first, GUESS]);
    box.scrollTop = 200;
    heights.measure(placed(300), 'c');
    expect(box.scrollTop).toBe(200);

    // And not held at all where the window draws the same rows.
    heights.hold(200);
    heights.hold(undefined);
    box.scrollTop = 900;
    heights.measure(placed(950), 'd');
    expect(box.scrollTop).toBe(900);
    unwatch();
  });

  it('forgets every height and measures the rows drawn again', () => {
    const heights = new WindowHeights(() => GUESS);
    const unwatch = heights.watch(scrollingBox(400, 4000));
    const row = placed(0);
    const unmeasure = heights.measure(row, 'row');
    const observer = FakeResizeObserver.of(row);
    observer.resize([row, 50]);
    expect(heights.reader()('row')).toBe(50);

    heights.clear();
    expect(heights.reader()('row')).toBeUndefined();
    expect(observer.observed.has(row)).toBe(true);
    unmeasure();
    expect(observer.observed.has(row)).toBe(false);
    unwatch();
  });

  it('lets go of the rows and of the frame it asked for when the box goes', () => {
    const heights = new WindowHeights(() => GUESS);
    const unwatch = heights.watch(scrollingBox(400, 4000));
    const row = placed(0);
    heights.measure(row, 'row');
    const observer = FakeResizeObserver.of(row);
    observer.resize([row, 50]);
    expect(frames.waiting()).toBe(1);

    unwatch();
    expect(observer.disconnected).toBe(true);
    expect(frames.waiting()).toBe(0);
  });

  it('flushes layout before observing a newly measured row', () => {
    const heights = new WindowHeights(() => GUESS);
    const unwatch = heights.watch(scrollingBox(400, 4000));
    const row = placed(0);
    const calls: string[] = [];
    const rectSpy = vi.spyOn(row, 'getBoundingClientRect').mockImplementation(() => {
      calls.push('getBoundingClientRect');
      return new DOMRect(0, 0, 200, 80);
    });
    const observeSpy = vi
      .spyOn(FakeResizeObserver.prototype, 'observe')
      .mockImplementation(function (this: FakeResizeObserver, target: Element) {
        calls.push('observe');
        this.observed.add(target);
      });
    try {
      heights.measure(row, 'row');
      expect(rectSpy).toHaveBeenCalledOnce();
      expect(observeSpy).toHaveBeenCalledOnce();
      expect(observeSpy).toHaveBeenCalledWith(row);
      expect(calls).toEqual(['getBoundingClientRect', 'observe']);
      expect(heights.reader()('row')).toBeUndefined();
    } finally {
      rectSpy.mockRestore();
      observeSpy.mockRestore();
      unwatch();
    }
  });
});
