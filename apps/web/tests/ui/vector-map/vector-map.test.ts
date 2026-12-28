import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import VectorMap from '$lib/components/vector-map/VectorMap.svelte';
import {
  archiveCredentials,
  localIdeographFontFamily,
  warmIdeographFont,
  type LoadedMapEngine,
} from '$lib/components/vector-map/map-engine.ts';

import { createFakeEngine, mapProps, mountMap } from './fake-map.ts';

describe('VectorMap lifecycle, teardown, and fallback', () => {
  let observeSpy: ReturnType<typeof vi.fn>;
  let disconnectSpy: ReturnType<typeof vi.fn>;
  const origResizeObserver = globalThis.ResizeObserver;

  beforeEach(() => {
    observeSpy = vi.fn();
    disconnectSpy = vi.fn();
    globalThis.ResizeObserver = class {
      observe = observeSpy;
      unobserve = vi.fn();
      disconnect = disconnectSpy;
    } as unknown as typeof ResizeObserver;
  });

  afterEach(() => {
    cleanup();
    globalThis.ResizeObserver = origResizeObserver;
  });

  it('mounts markers, routes, 2D/3D pitch toggle, attribution, and tears down cleanly on unmount', async () => {
    const fake = createFakeEngine();
    const onSelectPin = vi.fn();

    const { rendered, rec, emit } = await mountMap(fake, {
      pinTestIdPrefix: 'trip-map',
      onSelectPin,
    });
    expect(rec.options.localIdeographFontFamily).toBe("'Noto Sans KR', sans-serif");
    emit('load');

    await waitFor(() => {
      expect(rendered.getByTestId('vector-map').dataset.ready).toBe('true');
    });

    expect(rec.setData).toHaveBeenCalled();
    expect(rec.fitBounds).toHaveBeenCalled();
    expect(observeSpy).toHaveBeenCalledTimes(1);

    // Attribution shows Protomaps + OpenStreetMap contributors.
    const attr = rendered.getByTestId('vector-map-attribution');
    expect(attr.textContent).toContain('Protomaps');
    expect(attr.textContent).toContain('OpenStreetMap contributors');

    // Clicking a pin selects it.
    const stopPins = rendered.getAllByTestId('trip-map-pin');
    expect(stopPins).toHaveLength(2);
    const firstPin = stopPins[0];
    if (!firstPin) throw new Error('expected first stop pin');
    await fireEvent.click(firstPin);
    expect(onSelectPin).toHaveBeenCalledWith('s1');

    // 2D/3D pitch toggle updates map pitch.
    await fireEvent.click(rendered.getByTestId('vector-map-pitch'));
    expect(rec.easeTo).toHaveBeenCalledWith({ pitch: 45, duration: 250 });

    // Unmount deterministically disconnects ResizeObserver, removes markers, and removes WebGL map.
    rendered.unmount();
    expect(disconnectSpy).toHaveBeenCalledTimes(1);
    expect(fake.removedMarkers).toHaveLength(3);
    expect(rec.remove).toHaveBeenCalledTimes(1);
  });

  it('cancels mount mid-import so unmounting before engine resolves never creates a Map', async () => {
    const fake = createFakeEngine();
    let resolveEngine!: (engine: LoadedMapEngine) => void;
    const pendingEngine = new Promise<LoadedMapEngine>((resolve) => {
      resolveEngine = resolve;
    });

    const rendered = render(VectorMap, { props: mapProps(() => pendingEngine) });

    // Unmount while dynamic import is still in flight.
    rendered.unmount();
    resolveEngine(fake.engine);
    await Promise.resolve();
    await Promise.resolve();

    expect(fake.maps).toHaveLength(0);
  });

  it('calls onUnavailable and skips engine loading when WebGL is unavailable', async () => {
    const loadEngine = vi.fn();
    const onUnavailable = vi.fn();

    render(VectorMap, {
      props: mapProps(loadEngine, { checkWebGL: () => false, onUnavailable }),
    });

    await waitFor(() => {
      expect(onUnavailable).toHaveBeenCalledTimes(1);
    });
    expect(loadEngine).not.toHaveBeenCalled();
  });

  it.each([
    {
      name: '500 Internal Server Error on basemap source',
      event: { error: new Error('HTTP status 500'), sourceId: 'basemap' },
    },
    {
      name: '429 Too Many Requests on basemap source',
      event: { error: new Error('HTTP status 429'), sourceId: 'basemap' },
    },
    {
      name: '200 HTML (Bad magic) without sourceId',
      event: { error: new Error('Bad magic number in PMTiles header') },
    },
  ])(
    'triggers onUnavailable and prevents subsequent load from marking ready on $name',
    async ({ event }) => {
      const fake = createFakeEngine();
      const onUnavailable = vi.fn();
      const consoleError = vi.spyOn(console, 'error').mockImplementation(() => undefined);

      try {
        const { rendered, emit } = await mountMap(fake, { onUnavailable });
        emit('error', event);
        // Even if MapLibre emits a subsequent `load` event after source failure, ready stays false.
        emit('load');

        await waitFor(() => {
          expect(onUnavailable).toHaveBeenCalledTimes(1);
        });
        expect(rendered.getByTestId('vector-map').dataset.ready).toBe('false');
        expect(consoleError).toHaveBeenCalledWith(event.error);
      } finally {
        consoleError.mockRestore();
      }
    },
  );

  it('logs post-load non-fatal errors and setData rejections without triggering onUnavailable', async () => {
    const fake = createFakeEngine();
    const onUnavailable = vi.fn();
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => undefined);

    try {
      const { rendered, rec, emit } = await mountMap(fake, { onUnavailable });
      const routeError = new Error('geojson worker failed');
      rec.setData.mockRejectedValueOnce(routeError);
      emit('load');

      await waitFor(() => {
        expect(rendered.getByTestId('vector-map').dataset.ready).toBe('true');
      });

      const tileError = new Error('transient tile decode error');
      emit('error', { error: tileError, sourceId: 'basemap' });

      await waitFor(() => {
        expect(consoleError).toHaveBeenCalledWith(routeError);
        expect(consoleError).toHaveBeenCalledWith(tileError);
      });
      expect(onUnavailable).not.toHaveBeenCalled();
    } finally {
      consoleError.mockRestore();
    }
  });

  it('updates onSelectPin on reused pin buttons when callback changes from undefined', async () => {
    const fake = createFakeEngine();
    const firstHandler = vi.fn();
    const secondHandler = vi.fn();
    const { rendered, rec, emit } = await mountMap(fake, {
      pinTestIdPrefix: 'trip-map',
      onSelectPin: undefined,
    });
    expect(rec.options.localIdeographFontFamily).toBe("'Noto Sans KR', sans-serif");
    emit('load');

    await waitFor(() => {
      expect(rendered.getAllByTestId('trip-map-pin')).toHaveLength(2);
    });

    const firstPin = rendered.getAllByTestId('trip-map-pin')[0];
    if (!firstPin) throw new Error('expected first pin');
    await fireEvent.click(firstPin);
    expect(firstHandler).not.toHaveBeenCalled();

    await rendered.rerender({ onSelectPin: firstHandler });
    expect(fake.maps).toHaveLength(1);
    expect(rendered.getAllByTestId('trip-map-pin')[0]).toBe(firstPin);
    await fireEvent.click(firstPin);
    expect(firstHandler).toHaveBeenCalledWith('s1');

    await rendered.rerender({ onSelectPin: secondHandler });
    expect(fake.maps).toHaveLength(1);
    expect(rendered.getAllByTestId('trip-map-pin')[0]).toBe(firstPin);
    await fireEvent.click(firstPin);
    expect(secondHandler).toHaveBeenCalledWith('s1');
    expect(firstHandler).toHaveBeenCalledTimes(1);
  });

  it('derives localIdeographFontFamily from the document --font-sans-stack for locale-ordered CJK glyphs', async () => {
    const jpStack = "'Noto Sans JP', 'Noto Sans', 'Noto Sans KR', sans-serif";
    document.documentElement.style.setProperty('--font-sans-stack', jpStack);
    try {
      expect(localIdeographFontFamily()).toBe(jpStack);
      const { rec } = await mountMap(createFakeEngine());
      expect(rec.options.localIdeographFontFamily).toBe(jpStack);
    } finally {
      document.documentElement.style.removeProperty('--font-sans-stack');
    }
  });

  it('warms script-scoped ideograph font weights by document lang without throwing on load errors', async () => {
    const load = vi.fn().mockRejectedValueOnce(new Error('network')).mockResolvedValue([]);
    const origDesc = Object.getOwnPropertyDescriptor(document, 'fonts');
    const origLang = document.documentElement.lang;
    Object.defineProperty(document, 'fonts', {
      configurable: true,
      value: { load },
    });
    try {
      document.documentElement.lang = 'ko-KR';
      await expect(warmIdeographFont("'Noto Sans KR', sans-serif")).resolves.toBeUndefined();
      expect(load).toHaveBeenNthCalledWith(1, "400 16px 'Noto Sans KR', sans-serif", '한');
      expect(load).toHaveBeenNthCalledWith(2, "600 16px 'Noto Sans KR', sans-serif", '한');

      load.mockClear();
      document.documentElement.lang = 'en';
      await warmIdeographFont("'Noto Sans KR', sans-serif");
      expect(load).toHaveBeenCalledWith("400 16px 'Noto Sans KR', sans-serif", '한');
      expect(load).toHaveBeenCalledWith("600 16px 'Noto Sans KR', sans-serif", '한');

      load.mockClear();
      document.documentElement.lang = 'ja-JP';
      await warmIdeographFont("'Noto Sans JP', sans-serif");
      expect(load).toHaveBeenCalledWith("400 16px 'Noto Sans JP', sans-serif", 'あ漢');
      expect(load).toHaveBeenCalledWith("600 16px 'Noto Sans JP', sans-serif", 'あ漢');

      load.mockClear();
      document.documentElement.lang = 'zh-Hans';
      await warmIdeographFont("'Noto Sans SC', sans-serif");
      expect(load).toHaveBeenCalledWith("400 16px 'Noto Sans SC', sans-serif", '漢');
      expect(load).toHaveBeenCalledWith("600 16px 'Noto Sans SC', sans-serif", '漢');
    } finally {
      document.documentElement.lang = origLang;
      if (origDesc) Object.defineProperty(document, 'fonts', origDesc);
      else delete (document as unknown as Record<string, unknown>).fonts;
    }
  });

  it('mounts cleanly against an explicit first-party HTTPS basemap origin and passes omit vs same-origin credentials to FetchSource', async () => {
    const fake = createFakeEngine();
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    try {
      const { rendered, rec, emit } = await mountMap(fake, {
        basemap: { basePath: 'https://maps.fvoci.com', available: true },
      });
      expect(fake.fetchSources).toEqual([
        { url: 'https://maps.fvoci.com/planet.pmtiles', credentials: 'omit' },
      ]);

      // Error reset also re-registers FetchSource with credentials: 'omit'.
      emit('error', { error: new Error('HTTP status 500'), sourceId: 'basemap' });
      expect(fake.fetchSources).toEqual([
        { url: 'https://maps.fvoci.com/planet.pmtiles', credentials: 'omit' },
        { url: 'https://maps.fvoci.com/planet.pmtiles', credentials: 'omit' },
      ]);

      const style = rec.options.style as {
        sources: { basemap: { url: string } };
        glyphs: string;
        sprite: string;
      };
      expect(style.sources.basemap.url).toBe('pmtiles://https://maps.fvoci.com/planet.pmtiles');
      expect(style.glyphs).toBe('https://maps.fvoci.com/fonts/{fontstack}/{range}.pbf');
      expect(style.sprite).toBe('https://maps.fvoci.com/sprites/light');

      const transformRequest = rec.options.transformRequest as (url: string) => {
        url: string;
        credentials?: string;
      };
      expect(transformRequest('https://maps.fvoci.com/sprites/light.json')).toEqual({
        url: 'https://maps.fvoci.com/sprites/light.json',
        credentials: 'omit',
      });
      expect(() => transformRequest('https://evil.example/tile.pbf')).toThrow(/cross-origin/i);
      rendered.unmount();

      // Same-origin /api/geo registers FetchSource with credentials: 'same-origin'.
      const sameOriginFake = createFakeEngine();
      const { rendered: sameOriginRendered } = await mountMap(sameOriginFake);
      expect(sameOriginFake.fetchSources).toEqual([
        { url: `${window.location.origin}/api/geo/planet.pmtiles`, credentials: 'same-origin' },
      ]);
      expect(archiveCredentials(`${window.location.origin}/api/geo/planet.pmtiles`)).toBe(
        'same-origin',
      );
      expect(archiveCredentials('https://maps.fvoci.com/planet.pmtiles')).toBe('omit');
      sameOriginRendered.unmount();
    } finally {
      consoleError.mockRestore();
    }
  });
});
