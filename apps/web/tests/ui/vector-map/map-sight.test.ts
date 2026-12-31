import { cleanup, fireEvent, waitFor } from '@testing-library/svelte';
import type { ComponentProps } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type VectorMap from '$lib/components/vector-map/VectorMap.svelte';

import { createFakeEngine, layOut, mountMap, samplePins } from './fake-map.ts';

/** What tells the observers of a box that its size changed. */
function boxObservers(): Map<Element, () => void> {
  const observers = new Map<Element, () => void>();
  class Observer {
    readonly #told: () => void;
    constructor(told: () => void) {
      this.#told = told;
    }
    observe(target: Element): void {
      observers.set(target, this.#told);
    }
    unobserve = vi.fn();
    disconnect = vi.fn();
  }
  vi.stubGlobal('ResizeObserver', Observer);
  return observers;
}

/** The map drawn 400 px wide over `samplePins`, what lays it out, and what selects its pins. */
async function laidOut(props: Partial<ComponentProps<typeof VectorMap>> = {}) {
  const { rendered, rec, emit } = await mountMap(createFakeEngine(), props);
  emit('load');
  await waitFor(() => {
    expect(rendered.getByTestId('vector-map').dataset.ready).toBe('true');
  });
  const canvas = rendered.getByTestId('vector-map-canvas');
  const tools = rendered.getByTestId('vector-map-fit').parentElement;
  if (!tools) throw new Error('expected the tools');
  const lay = (clientHeight: number, offsetTop: number): void => {
    layOut(canvas, { clientWidth: 400, clientHeight });
    layOut(tools, { offsetWidth: 190, offsetLeft: 200, offsetTop });
  };
  /** Where the map goes as `ids` are selected, each pin standing at `x`, `y` until then. */
  const goesTo = async (x: number, y: number, contained = true, ids = ['s1']) => {
    await rendered.rerender({ pins: samplePins });
    rec.easeTo.mockClear();
    rec.places.set('any', { x, y, contained });
    await rendered.rerender({
      pins: samplePins.map((pin) => ({ ...pin, selected: ids.includes(pin.id) })),
    });
    return rec.easeTo.mock.calls.map(([to]) => to as { center: unknown; offset: [number, number] });
  };
  return { rendered, rec, lay, goesTo };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('a pin of the vector map in clear view', () => {
  it('goes to a pin once selected unless it is in clear view, and not again when the same one is read anew', async () => {
    const { rendered, rec, lay, goesTo } = await laidOut();
    expect(await goesTo(0, 0), 'the map not laid out').toEqual([]);
    lay(300, 220);
    for (const [where, x, y, contained, goes] of [
      ['the middle', 200, 150, true, false],
      ['the left edge', 40, 150, true, true],
      ['the right edge', 360, 150, true, true],
      ['the top edge', 200, 40, true, true],
      ['the bottom edge', 100, 250, true, true],
      ['behind the tools', 300, 215, true, true],
      ['beside the tools', 100, 215, true, false],
      ['out of the bounds', 200, 150, false, true],
    ] as const) {
      // To the middle of what is clear, and by no `padding`, which the map would keep.
      expect(await goesTo(x, y, contained), where).toEqual(
        goes ? [{ center: [126.978, 37.5665], offset: [0, -26], duration: 250 }] : [],
      );
    }
    await rendered.rerender({
      pins: samplePins.map((pin) => ({ ...pin, selected: pin.id === 's1' })),
    });
    expect(rec.easeTo).toHaveBeenCalledTimes(1);

    // Of a card with two places: neither while one is in clear view, else the nearer.
    rec.places.set(129.0756, { x: 200, y: 150, contained: true });
    expect(await goesTo(40, 150, true, ['s1', 's2'])).toEqual([]);
    rec.places.set(129.0756, { x: 380, y: 215, contained: true });
    expect(await goesTo(-900, 150, false, ['s1', 's2'])).toMatchObject([
      { center: [129.0756, 35.1796] },
    ]);
  });

  it.each([
    ['a tall map', { height: 300, toolsAt: 220, top: 56, bottom: 108, covers: true }],
    ['the low map of a phone', { height: 176, toolsAt: 96, top: 28, bottom: 108, covers: true }],
    ['two rows of tools', { height: 176, toolsAt: 48, top: 22, bottom: 150, covers: true }],
    // No pin fits above these: they are not kept clear of, by a fit or by what follows it.
    ['tools up to the top', { height: 100, toolsAt: 20, top: 26, bottom: 62, covers: false }],
  ])('leaves a pin where a fit or a move put it: %s', async (_map, at) => {
    const { rendered, rec, lay, goesTo } = await laidOut();
    lay(at.height, at.toolsAt);
    await fireEvent.click(rendered.getByTestId('vector-map-fit'));
    const padding = { top: at.top, bottom: at.bottom };
    expect(rec.fitBounds.mock.lastCall?.[1]).toMatchObject({ padding });
    expect(await goesTo(300, at.top), 'the highest of a fit').toEqual([]);
    expect(await goesTo(300, at.height - at.bottom), 'the lowest of a fit').toEqual([]);
    expect(await goesTo(300, at.toolsAt + 5), 'behind').toHaveLength(at.covers ? 1 : 0);
    const [moved] = await goesTo(300, 0, false);
    const y = at.height / 2 + (moved?.offset[1] ?? NaN);
    expect(await goesTo(300, y), 'one gone to').toEqual([]);
  });

  it('is fitted again, at once, where it was fitted in a pane that was not shown', async () => {
    // The map's is told as its pane is shown and put away.
    const observers = boxObservers();
    // Made and loaded with no size, as in a pane not shown: fitted, to the size the engine takes then.
    const { rendered, rec, lay } = await laidOut({ fitKey: 'day 1' });
    const resized = observers.get(rendered.getByTestId('vector-map-canvas'));
    if (!resized) throw new Error('expected the map to observe its box');
    const fits = (): unknown[] => rec.fitBounds.mock.calls.map(([, how]) => how);
    const eased = { padding: { top: 56, right: 56, bottom: 64, left: 56 }, maxZoom: 15 };
    expect(fits()).toEqual([
      { ...eased, duration: 0 },
      { ...eased, duration: 250 },
    ]);
    rec.fitBounds.mockClear();
    resized();
    expect(fits(), 'told of no size').toEqual([]);

    // The pane comes, a phone's low one: fitted to it at once, and once.
    const low = { padding: { top: 28, right: 56, bottom: 108, left: 56 }, maxZoom: 15 };
    lay(176, 96);
    resized();
    expect(rec.resize).toHaveBeenCalledTimes(2);
    expect(fits()).toEqual([{ ...low, duration: 0 }]);
    resized();
    await fireEvent.click(rendered.getByTestId('vector-map-fit'));
    resized();
    expect(fits(), 'one made with its size is not owed').toEqual([
      { ...low, duration: 0 },
      { ...low, duration: 250 },
    ]);

    // Put away, and other days shown meanwhile: that fit is owed too.
    rec.fitBounds.mockClear();
    lay(0, 0);
    resized();
    await rendered.rerender({ fitKey: 'day 2' });
    expect(fits()).toEqual([{ ...eased, duration: 250 }]);
    lay(176, 96);
    resized();
    expect(fits()).toEqual([
      { ...eased, duration: 250 },
      { ...low, duration: 0 },
    ]);

    // Put away once more, and another day shown before the map is told so: owed all the same.
    rec.fitBounds.mockClear();
    lay(0, 0);
    await rendered.rerender({ fitKey: 'day 3' });
    resized();
    expect(fits()).toEqual([{ ...eased, duration: 250 }]);
    lay(176, 96);
    resized();
    expect(fits(), 'fitted between the pane going and the map being told').toEqual([
      { ...eased, duration: 250 },
      { ...low, duration: 0 },
    ]);
  });

  it('has no size in a box without a width, whatever its height: fitted again once it has one', async () => {
    const observers = boxObservers();
    const { rendered, rec } = await laidOut();
    const canvas = rendered.getByTestId('vector-map-canvas');
    const wide = (clientWidth: number): void => {
      layOut(canvas, { clientWidth, clientHeight: 200 });
      observers.get(canvas)?.();
    };
    wide(0);
    await fireEvent.click(rendered.getByTestId('vector-map-fit'));
    rec.fitBounds.mockClear();
    wide(0);
    expect(rec.fitBounds).not.toHaveBeenCalled();
    wide(400);
    expect(rec.fitBounds).toHaveBeenCalledTimes(1);
    expect(rec.fitBounds.mock.lastCall?.[1]).toMatchObject({ duration: 0 });
    wide(500);
    expect(rec.fitBounds, 'no longer owed').toHaveBeenCalledTimes(1);
  });

  it('fits alone when what it shows and the pin selected change together', async () => {
    const { rendered, rec, lay } = await laidOut({ fitKey: 'day 1' });
    lay(400, 320);
    rec.places.set('any', { x: 390, y: 200, contained: true });
    rec.fitBounds.mockClear();
    const pins = samplePins.map((pin) => ({ ...pin, selected: pin.id === 's2' }));
    await rendered.rerender({ pins, fitKey: 'day 2' });
    expect(rec.fitBounds).toHaveBeenCalledTimes(1);
    expect(rec.easeTo).not.toHaveBeenCalled();
    await rendered.rerender({ pins: pins.map((pin) => ({ ...pin, selected: pin.id === 's1' })) });
    expect(rec.easeTo).toHaveBeenCalledTimes(1);
    expect(rec.fitBounds).toHaveBeenCalledTimes(1);
  });
});

describe('a vector map that fails before it loaded', () => {
  it('is given up once, for the basemap and not for what else is drawn', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const onUnavailable = vi.fn();
    const { rendered, emit } = await mountMap(createFakeEngine(), { onUnavailable });
    emit('error', { sourceId: 'fvoci-routes', error: new Error('routes') });
    expect(onUnavailable).not.toHaveBeenCalled();
    emit('error', { sourceId: 'basemap', error: new Error('tile') });
    emit('error', { sourceId: 'basemap', error: new Error('another tile') });
    emit('load');
    expect(onUnavailable).toHaveBeenCalledOnce();
    expect(logged.mock.calls.map(([error]) => (error as Error).message)).toEqual([
      'routes',
      'tile',
    ]);
    expect(rendered.getByTestId('vector-map').dataset.ready).toBe('false');
  });
});
