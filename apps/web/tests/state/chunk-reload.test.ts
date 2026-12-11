/**
 * A build newer than the tab's (`chunk-reload.svelte.ts`): found by the version
 * the server reports (`static/version.json`), asked for when a lazy chunk fails
 * and every minute while the tab is visible; bodies settled before it is said;
 * the page loaded anew once for a version, only when the server, asked again,
 * still has a newer one and every body was taken, and never while it is leaving.
 */
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';

import {
  LazyChunk,
  noteChunkFailure,
  registerActiveBodySettler,
  reloadOnce,
  staleBuild,
  updated,
} from '$lib/chunk-reload.svelte.ts';

import { versionOfScript } from '../../tools/build/version.ts';
import { resetStaleBuild } from '../support/stale-build.ts';

const OWN = '0123456789abcdef';
const NEWER = 'fedcba9876543210';

/** The page names the entry script of the build `version`. */
function runBuild(version: string, base = ''): void {
  const script = document.createElement('script');
  script.type = 'module';
  script.setAttribute('src', `${base}/static/index-${version}.js`);
  document.head.append(script);
}

/** The server reports `version`; the addresses asked and how are kept. */
function serverHas(version: unknown): { asked: [string, RequestInit | undefined][] } {
  const asked: [string, RequestInit | undefined][] = [];
  vi.stubGlobal('fetch', (input: string, init?: RequestInit) => {
    asked.push([input, init]);
    return Promise.resolve(Response.json({ version }));
  });
  return { asked };
}

/** `location`, with what loads the page anew kept instead of done. */
function watchedLocation(): { reload: ReturnType<typeof vi.fn> } {
  const place = { origin: window.location.origin, reload: vi.fn() };
  vi.stubGlobal('location', place);
  return place;
}

const failing = (): LazyChunk<string> =>
  new LazyChunk<string>(() => Promise.reject(new TypeError('Failed to fetch module')));

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(async () => {
  resetStaleBuild();
  await vi.advanceTimersByTimeAsync(0);
  vi.useRealTimers();
  document.head.replaceChildren();
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('the version the server reports', () => {
  it('is the page’s own: nothing is said', async () => {
    runBuild(OWN);
    const { asked } = serverHas(OWN);
    expect(await staleBuild.check()).toBe(false);
    expect(updated.current).toBe(false);
    expect(asked.map(([address, init]) => [address, init?.cache])).toEqual([
      ['/static/version.json', 'no-store'],
    ]);
    expect(asked[0]?.[1]?.signal).toBeInstanceOf(AbortSignal);
  });

  it('is read by the page as the build writes it', async () => {
    runBuild(OWN);
    serverHas(versionOfScript(`static/index-${OWN}.js`));
    expect(await staleBuild.check()).toBe(false);
  });

  it('is another: bodies are settled first, then it is said', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const order: string[] = [];
    const unregister = registerActiveBodySettler(
      async () => {
        await Promise.resolve();
        order.push(`settled while ${updated.current ? 'said' : 'unsaid'}`);
        return true;
      },
      () => false,
    );
    expect(await staleBuild.check()).toBe(true);
    expect(order).toEqual(['settled while unsaid']);
    expect(updated.current).toBe(true);
    expect(staleBuild.live).toBe(NEWER);
    unregister();
  });

  it('is asked for under the path the app is served at', async () => {
    const meta = document.createElement('meta');
    meta.setAttribute('name', 'fvoci:base');
    meta.setAttribute('content', '/boards/');
    document.head.append(meta);
    runBuild(OWN, '/boards');
    const { asked } = serverHas(NEWER);
    expect(await staleBuild.check()).toBe(true);
    expect(asked.map(([address]) => address)).toEqual(['/boards/static/version.json']);
  });

  it('says nothing when it cannot be read, or is none', async () => {
    runBuild(OWN);
    const answers: (() => Promise<Response>)[] = [
      () => Promise.reject(new TypeError('Failed to fetch')),
      () => Promise.resolve(new Response('not found\n', { status: 404 })),
      () => Promise.resolve(new Response('<!doctype html>', { status: 200 })),
      () => Promise.resolve(Response.json({ version: 7 })),
      () => Promise.resolve(Response.json({})),
    ];
    for (const answer of answers) {
      vi.stubGlobal('fetch', answer);
      expect(await staleBuild.check()).toBe(false);
    }
    expect(updated.current).toBe(false);
  });

  it('is none when no answer comes in 5 s', async () => {
    runBuild(OWN);
    vi.stubGlobal(
      'fetch',
      (_input: string, init: RequestInit) =>
        new Promise((_resolve, reject) => {
          init.signal?.addEventListener('abort', () => {
            reject(new DOMException('The operation was aborted.', 'AbortError'));
          });
        }),
    );
    const asking = staleBuild.check();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(await asking).toBe(false);
  });

  it('is asked for again once a newer build is known: one newer again is seen', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    staleBuild.watch();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(staleBuild.live).toBe(NEWER);
    serverHas('00000000000000aa');
    await vi.advanceTimersByTimeAsync(60_000);
    expect(staleBuild.live).toBe('00000000000000aa');
  });

  it.each([
    ['the development server', '/src/app/main.ts'],
    ['the frame of the file viewer', `/static/viewer-frame-${OWN}.js`],
  ])('is not asked for by a document that is not a built page: %s', async (_what, src) => {
    const script = document.createElement('script');
    script.type = 'module';
    script.setAttribute('src', src);
    document.head.append(script);
    const { asked } = serverHas(NEWER);
    expect(await staleBuild.check()).toBe(false);
    expect(asked).toEqual([]);
  });

  it('is asked for every minute while the tab is visible, and not while it is hidden', async () => {
    runBuild(OWN);
    const { asked } = serverHas(OWN);
    let visibility: DocumentVisibilityState = 'visible';
    vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() => visibility);
    staleBuild.watch();
    await vi.advanceTimersByTimeAsync(59_999);
    expect(asked).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1);
    expect(asked).toHaveLength(1);
    visibility = 'hidden';
    await vi.advanceTimersByTimeAsync(180_000);
    expect(asked).toHaveLength(1);
    visibility = 'visible';
    serverHas(NEWER);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(updated.current).toBe(true);
  });
});

describe('a lazy chunk that fails to load', () => {
  it('under a newer build loads the page anew, once, with bodies settled first', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const place = watchedLocation();
    const order: string[] = [];
    place.reload.mockImplementation(() => order.push('reloaded'));
    const unregister = registerActiveBodySettler(
      () => {
        order.push('settled');
        return Promise.resolve(true);
      },
      () => false,
    );

    const first = failing();
    first.ensure();
    await vi.waitFor(() => {
      expect(place.reload).toHaveBeenCalledTimes(1);
    });
    expect(first.failed).toBe(true);
    // Settled before the build is said, and again before the page goes.
    expect(order).toEqual(['settled', 'settled', 'reloaded']);

    // The page came back on the old build (a server that still gives it): the same
    // version reported again loads nothing anew, and the reader keeps the banner.
    resetStaleBuild({ keepReloaded: true });
    const second = failing();
    second.ensure();
    await vi.waitFor(() => {
      expect(second.failed).toBe(true);
      expect(updated.current).toBe(true);
    });
    expect(await noteChunkFailure()).toBe(false);
    expect(place.reload).toHaveBeenCalledTimes(1);
    unregister();
  });

  it('in a page that came back on its old build loads it anew for a build newer again', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const place = watchedLocation();
    expect(await noteChunkFailure()).toBe(true);
    // As a page that came back on its build, was told of NEWER again and loaded nothing anew.
    expect(await noteChunkFailure()).toBe(false);
    serverHas('00000000000000aa');
    expect(await noteChunkFailure()).toBe(true);
    expect(place.reload).toHaveBeenCalledTimes(2);
  });

  it('under a known newer build loads nothing anew when the server does not answer', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const place = watchedLocation();
    expect(await staleBuild.check()).toBe(true);
    const answers: (() => Promise<Response>)[] = [
      () => Promise.reject(new TypeError('Failed to fetch')),
      () => Promise.resolve(new Response('bad gateway', { status: 502 })),
    ];
    for (const answer of answers) {
      vi.stubGlobal('fetch', answer);
      expect(await noteChunkFailure()).toBe(false);
    }
    expect(place.reload).not.toHaveBeenCalled();
    expect(updated.current).toBe(true);
  });

  it('keeps the page while a body holds writing the server has not taken', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const place = watchedLocation();
    let taken = false;
    const unregister = registerActiveBodySettler(
      () => Promise.resolve(taken),
      () => !taken,
    );
    expect(await noteChunkFailure()).toBe(false);
    expect(place.reload).not.toHaveBeenCalled();
    expect(updated.current).toBe(true);
    taken = true;
    expect(await noteChunkFailure()).toBe(true);
    expect(place.reload).toHaveBeenCalledTimes(1);
    unregister();
  });

  it('keeps the page when a body that answered is written to while another is answered', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const place = watchedLocation();
    expect(await staleBuild.check()).toBe(true);
    let written = false;
    const first = registerActiveBodySettler(
      () => Promise.resolve(true),
      () => written,
    );
    onTestFinished(first);
    const answers: ((taken: boolean) => void)[] = [];
    const second = registerActiveBodySettler(
      () =>
        new Promise((resolve) => {
          answers.push(resolve);
        }),
      () => false,
    );
    onTestFinished(second);
    const failed = noteChunkFailure();
    await vi.waitFor(() => {
      expect(answers).toHaveLength(2);
    });
    // The first has answered that the server has all of it; the reader writes in it now.
    written = true;
    for (const answer of answers) answer(true);
    expect(await failed).toBe(false);
    expect(place.reload).not.toHaveBeenCalled();
    second();
    // Once the server has that too, the next failed chunk loads the page anew.
    written = false;
    expect(await noteChunkFailure()).toBe(true);
    expect(place.reload).toHaveBeenCalledTimes(1);
  });

  it('may load the page anew for a version again when the reader held it back and stayed', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const place = watchedLocation();
    place.reload.mockImplementation(() =>
      window.dispatchEvent(new Event('beforeunload', { cancelable: true })),
    );
    const unsaved = (event: Event): void => {
      event.preventDefault();
    };
    window.addEventListener('beforeunload', unsaved);
    onTestFinished(() => {
      window.removeEventListener('beforeunload', unsaved);
    });
    expect(await noteChunkFailure()).toBe(true);
    expect(sessionStorage.getItem('fvoci:reloaded-for')).toBe(NEWER);
    // The browser asks; the reader stays, and acts on the page.
    window.dispatchEvent(new Event('pointerdown'));
    expect(sessionStorage.getItem('fvoci:reloaded-for')).toBeNull();
    // The work saved, the next failed chunk loads the page anew.
    window.removeEventListener('beforeunload', unsaved);
    expect(await noteChunkFailure()).toBe(true);
    expect(place.reload).toHaveBeenCalledTimes(2);
    // Held back by nothing, and only slow: it keeps its mark, so the old page loops not.
    await vi.advanceTimersByTimeAsync(1_500);
    window.dispatchEvent(new Event('pointerdown'));
    expect(sessionStorage.getItem('fvoci:reloaded-for')).toBe(NEWER);
    expect(await noteChunkFailure()).toBe(false);
    expect(place.reload).toHaveBeenCalledTimes(2);
  });

  it('under a build newer again loads the page anew for that one too', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const place = watchedLocation();
    expect(await noteChunkFailure()).toBe(true);
    await vi.waitFor(() => {
      expect(place.reload).toHaveBeenCalledTimes(1);
    });
    resetStaleBuild({ keepReloaded: true });
    serverHas('00000000000000aa');
    expect(await noteChunkFailure()).toBe(true);
    await vi.waitFor(() => {
      expect(place.reload).toHaveBeenCalledTimes(2);
    });
  });

  it('under the page’s own build loads nothing anew: the chunk is only failed', async () => {
    runBuild(OWN);
    const { asked } = serverHas(OWN);
    const place = watchedLocation();
    const chunk = failing();
    chunk.ensure();
    await vi.waitFor(() => {
      expect(chunk.failed).toBe(true);
    });
    expect(asked).toHaveLength(1);
    expect(place.reload).not.toHaveBeenCalled();
  });

  it('loads nothing anew in a tab that cannot keep that it did', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const place = watchedLocation();
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('The quota has been exceeded.', 'QuotaExceededError');
    });
    expect(await noteChunkFailure()).toBe(false);
    expect(updated.current).toBe(true);
    expect(place.reload).not.toHaveBeenCalled();
  });

  it('warmed in advance and failed is no reason to ask or to load anew', async () => {
    runBuild(OWN);
    const { asked } = serverHas(NEWER);
    const place = watchedLocation();
    const chunk = failing();
    chunk.prefetch();
    await vi.advanceTimersByTimeAsync(0);
    expect(chunk.failed).toBe(false);
    expect(asked).toEqual([]);
    expect(place.reload).not.toHaveBeenCalled();
  });
});

describe('a step to another address under a newer build', () => {
  it('loads the page anew once the steps are written, and once only', async () => {
    runBuild(OWN);
    serverHas(NEWER);
    const place = watchedLocation();
    const order: string[] = [];
    place.reload.mockImplementation(() => order.push('reloaded'));
    expect(await staleBuild.check()).toBe(true);
    let write = (): void => undefined;
    const steps = reloadOnce((reload) => {
      order.push('steps written');
      write = reload;
    });
    // A failed chunk meanwhile joins the step's: the page goes once, after the steps.
    const failed = noteChunkFailure();
    await vi.waitFor(() => {
      expect(order).toEqual(['steps written']);
    });
    write();
    expect(await steps).toBe(true);
    expect(await failed).toBe(true);
    expect(await reloadOnce()).toBe(false);
    expect(order).toEqual(['steps written', 'reloaded']);
  });
});

describe('a page on its way to another', () => {
  it('asks for no version and loads nothing anew, though its chunks fail', async () => {
    runBuild(OWN);
    const { asked } = serverHas(NEWER);
    const place = watchedLocation();
    let reject: (reason: unknown) => void = () => undefined;
    const chunk = new LazyChunk<string>(
      () =>
        new Promise((_resolve, rejected) => {
          reject = rejected;
        }),
    );
    chunk.ensure();
    window.dispatchEvent(new Event('beforeunload'));
    expect(await staleBuild.check()).toBe(false);
    reject(new TypeError('Fetch API cannot load module'));
    await vi.advanceTimersByTimeAsync(0);
    expect(chunk.failed).toBe(true);
    expect(asked).toEqual([]);
    expect(place.reload).not.toHaveBeenCalled();
    expect(updated.current).toBe(false);
  });

  it('is leaving still when a handler held it back, until the reader is seen to stay', async () => {
    runBuild(OWN);
    const { asked } = serverHas(NEWER);
    watchedLocation();
    const holdBack = (event: Event): void => {
      event.preventDefault();
    };
    window.addEventListener('beforeunload', holdBack, { once: true });
    window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
    // The browser asks the reader, who may still go.
    expect(await staleBuild.check()).toBe(false);
    expect(asked).toEqual([]);
    window.dispatchEvent(new Event('focus'));
    expect(await staleBuild.check()).toBe(true);
  });

  it('is leaving still when an element takes the focus: only the window’s own is a sign', async () => {
    runBuild(OWN);
    const { asked } = serverHas(NEWER);
    watchedLocation();
    const field = document.createElement('input');
    document.body.append(field);
    window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
    field.dispatchEvent(new FocusEvent('focus'));
    expect(await staleBuild.check()).toBe(false);
    expect(asked).toEqual([]);
    window.dispatchEvent(new FocusEvent('focus'));
    expect(await staleBuild.check()).toBe(true);
  });

  it('is taken to stay 1,500 ms after a `beforeunload` that nothing followed', async () => {
    runBuild(OWN);
    const { asked } = serverHas(NEWER);
    watchedLocation();
    // A navigation answered with a download, or with nothing.
    window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
    await vi.advanceTimersByTimeAsync(1_499);
    expect(await staleBuild.check()).toBe(false);
    expect(asked).toEqual([]);
    await vi.advanceTimersByTimeAsync(1);
    expect(await staleBuild.check()).toBe(true);
  });

  it('hidden, is leaving until it is shown again, however long that takes', async () => {
    runBuild(OWN);
    const { asked } = serverHas(NEWER);
    watchedLocation();
    window.dispatchEvent(new Event('beforeunload'));
    window.dispatchEvent(new PageTransitionEvent('pagehide', { persisted: true }));
    await vi.advanceTimersByTimeAsync(10_000);
    expect(await staleBuild.check()).toBe(false);
    expect(asked).toEqual([]);
    window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }));
    expect(await staleBuild.check()).toBe(true);
  });

  it('keeps a chunk failed across the back-forward cache, so that a retry loads it', async () => {
    runBuild(OWN);
    const { asked } = serverHas(OWN);
    let attempts = 0;
    const chunk = new LazyChunk<string>(() => {
      attempts += 1;
      return attempts === 1
        ? Promise.reject(new TypeError('aborted during pagehide'))
        : Promise.resolve({ default: 'LoadedView' });
    });
    window.dispatchEvent(new PageTransitionEvent('pagehide', { persisted: true }));
    chunk.ensure();
    await vi.waitFor(() => {
      expect(chunk.loading).toBe(false);
    });
    expect(asked).toEqual([]);
    expect(chunk.failed).toBe(true);
    window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }));
    chunk.retry();
    await vi.waitFor(() => {
      expect(chunk.value).toBe('LoadedView');
    });
    expect(chunk.failed).toBe(false);
  });
});
