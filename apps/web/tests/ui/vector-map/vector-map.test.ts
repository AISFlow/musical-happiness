import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import VectorMap from '$lib/components/vector-map/VectorMap.svelte';
import {
  archiveCredentials,
  localIdeographFontFamily,
  warmIdeographFont,
  type LoadedMapEngine,
} from '$lib/components/vector-map/map-engine.ts';
import type { VectorMapPin, VectorMapRoute } from '$lib/components/vector-map/types.ts';

type SpyFn = ReturnType<typeof vi.fn<(...args: unknown[]) => void>>;

interface FakeMapRecord {
  options: Record<string, unknown>;
  listeners: Map<string, ((event: unknown) => void)[]>;
  setData: ReturnType<typeof vi.fn<(...args: unknown[]) => Promise<void>>>;
  fitBounds: SpyFn;
  easeTo: SpyFn;
  zoomIn: SpyFn;
  zoomOut: SpyFn;
  resize: SpyFn;
  remove: SpyFn;
  setStyle: SpyFn;
}

function createFakeEngine() {
  const maps: FakeMapRecord[] = [];
  const removedMarkers: HTMLElement[] = [];
  const fetchSources: { url: string; credentials?: string | undefined }[] = [];
  const protocolEntries = new Map<string, FakePMTiles>();

  class FakeMarker {
    readonly element: HTMLElement;
    constructor(opts: { element: HTMLElement }) {
      this.element = opts.element;
    }
    setLngLat(): this {
      return this;
    }
    addTo(map: { _container: HTMLElement }): this {
      map._container.appendChild(this.element);
      return this;
    }
    remove(): void {
      removedMarkers.push(this.element);
      this.element.remove();
    }
  }

  class FakeMap {
    readonly _container: HTMLElement;
    readonly _record: FakeMapRecord;
    constructor(options: Record<string, unknown>) {
      this._container = options.container as HTMLElement;
      this._record = {
        options,
        listeners: new Map(),
        setData: vi.fn(async () => undefined),
        fitBounds: vi.fn(),
        easeTo: vi.fn(),
        zoomIn: vi.fn(),
        zoomOut: vi.fn(),
        resize: vi.fn(),
        remove: vi.fn(),
        setStyle: vi.fn(),
      };
      maps.push(this._record);
    }
    on(event: string, cb: (e: unknown) => void): void {
      const list = this._record.listeners.get(event) ?? [];
      list.push(cb);
      this._record.listeners.set(event, list);
    }
    getSource(name: string) {
      return name === 'fvoci-routes' ? { setData: this._record.setData } : undefined;
    }
    fitBounds(...args: unknown[]): void {
      this._record.fitBounds(...args);
    }
    easeTo(...args: unknown[]): void {
      this._record.easeTo(...args);
    }
    zoomIn(...args: unknown[]): void {
      this._record.zoomIn(...args);
    }
    zoomOut(...args: unknown[]): void {
      this._record.zoomOut(...args);
    }
    resize(): void {
      this._record.resize();
    }
    remove(): void {
      this._record.remove();
    }
    setStyle(...args: unknown[]): void {
      this._record.setStyle(...args);
    }
    getBounds() {
      return { contains: () => true };
    }
  }

  class FakeFetchSource {
    readonly url: string;
    readonly credentials?: string | undefined;
    constructor(url: string, _headers?: Headers, credentials?: string) {
      this.url = url;
      this.credentials = credentials;
      fetchSources.push({ url, credentials });
    }
    getKey(): string {
      return this.url;
    }
  }
  class FakePMTiles {
    readonly source: FakeFetchSource;
    constructor(source: FakeFetchSource) {
      this.source = source;
    }
  }

  const fakeProtocol = {
    get: (url: string) => protocolEntries.get(url),
    add: (entry: FakePMTiles) => {
      protocolEntries.set(entry.source.getKey(), entry);
    },
  };

  const engine = {
    maplibregl: { Map: FakeMap, Marker: FakeMarker },
    pmtiles: { FetchSource: FakeFetchSource, PMTiles: FakePMTiles },
    protocol: fakeProtocol,
  } as unknown as LoadedMapEngine;

  return { engine, maps, removedMarkers, fetchSources };
}

const samplePins: VectorMapPin[] = [
  { id: 's1', lat: 37.5665, lng: 126.978, label: '① Seoul', badge: '1', kind: 'stop' },
  { id: 's2', lat: 35.1796, lng: 129.0756, label: '② Busan', badge: '2', kind: 'stop' },
  {
    id: 'lodging:h1',
    lat: 35.1587,
    lng: 129.1604,
    label: 'Haeundae Hotel',
    badge: '🏨',
    kind: 'lodging',
  },
];
const sampleRoutes: VectorMapRoute[] = [
  {
    id: 'leg1',
    points: [
      { lat: 37.5665, lng: 126.978 },
      { lat: 35.1796, lng: 129.0756 },
    ],
  },
];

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

    const rendered = render(VectorMap, {
      props: {
        basemap: { basePath: '/api/geo', available: true },
        pins: samplePins,
        routes: sampleRoutes,
        ariaLabel: 'Route map',
        pinTestIdPrefix: 'trip-map',
        onSelectPin,
        loadEngine: async () => fake.engine,
        checkWebGL: () => true,
      },
    });

    await waitFor(() => {
      expect(fake.maps).toHaveLength(1);
    });
    const rec = fake.maps[0];
    if (!rec) throw new Error('expected fake map');
    expect(rec.options.localIdeographFontFamily).toBe("'Noto Sans KR', sans-serif");
    for (const cb of rec.listeners.get('load') ?? []) cb({});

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

    const rendered = render(VectorMap, {
      props: {
        basemap: { basePath: '/api/geo', available: true },
        pins: samplePins,
        routes: sampleRoutes,
        ariaLabel: 'Cancelled map',
        loadEngine: () => pendingEngine,
        checkWebGL: () => true,
      },
    });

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
      props: {
        basemap: { basePath: '/api/geo', available: true },
        pins: samplePins,
        ariaLabel: 'Fallback map',
        loadEngine,
        checkWebGL: () => false,
        onUnavailable,
      },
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
        const rendered = render(VectorMap, {
          props: {
            basemap: { basePath: '/api/geo', available: true },
            pins: samplePins,
            routes: sampleRoutes,
            ariaLabel: 'Failing basemap',
            loadEngine: async () => fake.engine,
            checkWebGL: () => true,
            onUnavailable,
          },
        });

        await waitFor(() => {
          expect(fake.maps).toHaveLength(1);
        });
        const rec = fake.maps[0];
        if (!rec) throw new Error('expected fake map');

        for (const cb of rec.listeners.get('error') ?? []) cb(event);
        // Even if MapLibre emits a subsequent `load` event after source failure, ready stays false.
        for (const cb of rec.listeners.get('load') ?? []) cb({});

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
      const rendered = render(VectorMap, {
        props: {
          basemap: { basePath: '/api/geo', available: true },
          pins: samplePins,
          routes: sampleRoutes,
          ariaLabel: 'Runtime error map',
          loadEngine: async () => fake.engine,
          checkWebGL: () => true,
          onUnavailable,
        },
      });

      await waitFor(() => {
        expect(fake.maps).toHaveLength(1);
      });
      const rec = fake.maps[0];
      if (!rec) throw new Error('expected fake map');

      const routeError = new Error('geojson worker failed');
      rec.setData.mockRejectedValueOnce(routeError);
      for (const cb of rec.listeners.get('load') ?? []) cb({});

      await waitFor(() => {
        expect(rendered.getByTestId('vector-map').dataset.ready).toBe('true');
      });

      const tileError = new Error('transient tile decode error');
      for (const cb of rec.listeners.get('error') ?? []) {
        cb({ error: tileError, sourceId: 'basemap' });
      }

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
    const loadEngine = async () => fake.engine;
    const checkWebGL = () => true;
    const basemap = { basePath: '/api/geo', available: true };

    const rendered = render(VectorMap, {
      props: {
        basemap,
        pins: samplePins,
        routes: sampleRoutes,
        ariaLabel: 'Reused pin callback map',
        pinTestIdPrefix: 'trip-map',
        onSelectPin: undefined,
        loadEngine,
        checkWebGL,
      },
    });

    await waitFor(() => {
      expect(fake.maps).toHaveLength(1);
    });
    const rec = fake.maps[0];
    if (!rec) throw new Error('expected fake map');
    expect(rec.options.localIdeographFontFamily).toBe("'Noto Sans KR', sans-serif");
    for (const cb of rec.listeners.get('load') ?? []) cb({});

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
      const fake = createFakeEngine();
      render(VectorMap, {
        props: {
          basemap: { basePath: '/api/geo', available: true },
          pins: samplePins,
          routes: sampleRoutes,
          ariaLabel: 'Japanese route map',
          loadEngine: async () => fake.engine,
          checkWebGL: () => true,
        },
      });
      await waitFor(() => {
        expect(fake.maps).toHaveLength(1);
      });
      expect(fake.maps[0]?.options.localIdeographFontFamily).toBe(jpStack);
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
      const rendered = render(VectorMap, {
        props: {
          basemap: { basePath: 'https://maps.fvoci.com', available: true },
          pins: samplePins,
          routes: sampleRoutes,
          ariaLabel: 'Direct R2 basemap',
          loadEngine: async () => fake.engine,
          checkWebGL: () => true,
        },
      });

      await waitFor(() => {
        expect(fake.maps).toHaveLength(1);
      });
      const rec = fake.maps[0];
      if (!rec) throw new Error('expected fake map');

      expect(fake.fetchSources).toEqual([
        { url: 'https://maps.fvoci.com/planet.pmtiles', credentials: 'omit' },
      ]);

      // Error reset also re-registers FetchSource with credentials: 'omit'.
      for (const cb of rec.listeners.get('error') ?? []) {
        cb({ error: new Error('HTTP status 500'), sourceId: 'basemap' });
      }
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
      const sameOriginRendered = render(VectorMap, {
        props: {
          basemap: { basePath: '/api/geo', available: true },
          pins: samplePins,
          routes: sampleRoutes,
          ariaLabel: 'Same-origin basemap',
          loadEngine: async () => sameOriginFake.engine,
          checkWebGL: () => true,
        },
      });
      await waitFor(() => {
        expect(sameOriginFake.maps).toHaveLength(1);
      });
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
