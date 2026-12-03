/**
 * `TripRouteMap`'s picture of the map is asked of the organization's map
 * service. An answer that comes after the map is gone (the reader switched
 * tabs, folded the map or left the trip) is dropped: it makes no object URL,
 * which nothing would revoke once the map's cleanup has run.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import TripRouteMap from '$lib/features/trip/TripRouteMap.svelte';

const made = vi.fn((_blob: Blob) => 'blob:picture');
const revoked = vi.fn((_url: string) => undefined);

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe(): void {
        // The map is measured as jsdom has it: no size, and no change of it.
      }
      unobserve(): void {
        // Nothing is watched.
      }
      disconnect(): void {
        // Nothing is watched.
      }
    },
  );
  URL.createObjectURL = made;
  URL.revokeObjectURL = revoked;
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  made.mockClear();
  revoked.mockClear();
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

/** The map with its picture on the way: the reader has pressed the picture's toggle. */
async function askedPicture() {
  const pending = deferred<Blob>();
  const picture = vi.fn((_width: number, _height: number) => pending.promise);
  const view = render(TripRouteMap, {
    props: {
      stops: [],
      numbers: new Map<string, number>(),
      lodgings: [],
      planB: [],
      selected: undefined,
      onSelect: vi.fn(),
      fitKey: '2031-05-01',
      picture,
    },
  });
  await fireEvent.click(screen.getByTestId('trip-map-picture-toggle'));
  await waitFor(() => {
    expect(picture).toHaveBeenCalledTimes(1);
  });
  return { view, pending };
}

describe('the picture of the map', () => {
  it('is shown, and its URL revoked with the map, when the answer comes while it is there', async () => {
    const { view, pending } = await askedPicture();
    pending.resolve(new Blob(['png']));
    await screen.findByTestId('trip-map-picture');
    expect(made).toHaveBeenCalledTimes(1);
    view.unmount();
    expect(revoked).toHaveBeenCalledWith('blob:picture');
  });

  it('is dropped when the answer comes after the map is gone: no URL is made to be kept for good', async () => {
    const { view, pending } = await askedPicture();
    view.unmount();
    pending.resolve(new Blob(['png']));
    await tick();
    await Promise.resolve();
    await tick();
    expect(made).not.toHaveBeenCalled();
  });
});
