/**
 * `TripRouteMap`'s picture of the map is asked of the organization's map
 * service. An answer that comes after the map is gone (the reader switched
 * tabs, folded the map or left the trip) is dropped: it makes no object URL,
 * which nothing would revoke once the map's cleanup has run. One that came
 * is revoked at once when the map goes, or the service's picture is withdrawn,
 * in the very turn it was made in: before the effects that follow state have
 * run, which is when a cleanup written as one would have been too late.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import TripRouteMap from '$lib/features/trip/TripRouteMap.svelte';

import RouteMapHarness from './RouteMapHarness.svelte';

const made = vi.fn((_blob: Blob) => 'blob:picture');
const revoked = vi.fn((_url: string) => undefined);
let boxSize = { width: 480, height: 320 };
let notifyResize: ((size: { width: number; height: number }) => void) | undefined;

beforeEach(() => {
  boxSize = { width: 480, height: 320 };
  notifyResize = undefined;
  vi.stubGlobal(
    'ResizeObserver',
    class {
      readonly #cb: ResizeObserverCallback;
      constructor(cb: ResizeObserverCallback) {
        this.#cb = cb;
      }
      observe(target: Element): void {
        const fire = (size: { width: number; height: number }) => {
          this.#cb(
            [
              {
                target,
                contentRect: { width: size.width, height: size.height },
              } as ResizeObserverEntry,
            ],
            this,
          );
        };
        notifyResize = fire;
        if (boxSize.width > 0 && boxSize.height > 0) fire(boxSize);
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
  const picture = vi.fn((_width: number, _height: number, _signal: AbortSignal) => pending.promise);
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
  return { view, pending, picture };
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

describe('the URL of the picture, made and then lost track of in the same turn', () => {
  /**
   * The picture's answer is in, and `act` (a press of the harness's button) comes in the
   * microtask that follows the URL being made: before the effects that follow state have run.
   */
  async function answeredWhile(act: 'harness-fold' | 'harness-withdraw') {
    const pending = deferred<Blob>();
    const picture = vi.fn(
      (_width: number, _height: number, _signal: AbortSignal) => pending.promise,
    );
    const view = render(RouteMapHarness, {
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
    made.mockImplementationOnce(() => {
      queueMicrotask(() => {
        screen.getByTestId(act).click();
      });
      return 'blob:picture';
    });
    pending.resolve(new Blob(['png']));
    await waitFor(() => {
      expect(made).toHaveBeenCalledTimes(1);
    });
    await tick();
    await new Promise((resolve) => setTimeout(resolve, 0));
    await tick();
    return view;
  }

  it('is revoked when the map is folded away before anything followed the state it was put in', async () => {
    await answeredWhile('harness-fold');
    expect(screen.queryByTestId('trip-map')).toBeNull();
    expect(revoked.mock.calls).toEqual([['blob:picture']]);
  });

  it('is revoked when the picture is withdrawn in that turn, with the map still there, and once', async () => {
    const view = await answeredWhile('harness-withdraw');
    expect(screen.queryByTestId('trip-map-picture')).toBeNull();
    expect(revoked.mock.calls).toEqual([['blob:picture']]);
    view.unmount();
    expect(revoked).toHaveBeenCalledTimes(1);
  });

  it('is revoked, and only it, when the picture of other days takes its place', async () => {
    const { view, pending } = await askedPicture();
    made.mockImplementationOnce(() => 'blob:first').mockImplementationOnce(() => 'blob:second');
    pending.resolve(new Blob(['png']));
    await waitFor(() => {
      expect(screen.getByTestId('trip-map-picture').getAttribute('src')).toBe('blob:first');
    });

    await view.rerender({ fitKey: '2031-05-02' });
    await waitFor(() => {
      expect(screen.getByTestId('trip-map-picture').getAttribute('src')).toBe('blob:second');
    });
    expect(revoked.mock.calls).toEqual([['blob:first']]);

    view.unmount();
    expect(revoked.mock.calls).toEqual([['blob:first'], ['blob:second']]);
  });

  it('skips 0x0 pre-layout renders, clamps >640px sizes with aspect ratio, and aborts stale asks', async () => {
    boxSize = { width: 0, height: 0 };
    const signals: AbortSignal[] = [];
    const picture = vi.fn((_width: number, _height: number, signal: AbortSignal) => {
      signals.push(signal);
      return deferred<Blob>().promise;
    });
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
    await tick();
    expect(picture).not.toHaveBeenCalled();

    // 2560px / tablet side panel (>640px) scales proportionally into 64..=640.
    notifyResize?.({ width: 800, height: 600 });
    await waitFor(() => {
      expect(picture).toHaveBeenCalledTimes(1);
    });
    expect(picture.mock.calls[0]?.slice(0, 2)).toEqual([640, 480]);
    expect(signals[0]?.aborted).toBe(false);

    // Switching days aborts the previous in-flight request.
    await view.rerender({ fitKey: '2031-05-02' });
    await waitFor(() => {
      expect(picture).toHaveBeenCalledTimes(2);
    });
    expect(signals[0]?.aborted).toBe(true);
    expect(signals[1]?.aborted).toBe(false);

    view.unmount();
    expect(signals[1]?.aborted).toBe(true);
  });
});
