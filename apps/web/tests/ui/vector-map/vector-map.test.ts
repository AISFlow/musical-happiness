import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte';
import type { ComponentProps } from 'svelte';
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
  /** Where the map says any pin is, and whether that is within its bounds. */
  pin: { x: number; y: number; contained: boolean };
}

const newRecord = (options: Record<string, unknown>): FakeMapRecord => ({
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
  pin: { x: 0, y: 0, contained: true },
});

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
      this._record = newRecord(options);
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
      return { contains: () => this._record.pin.contained };
    }
    project() {
      return this._record.pin;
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

/** What every test gives the map, but for `props`. */
const mapProps = (
  loadEngine: () => Promise<LoadedMapEngine>,
  props: Partial<ComponentProps<typeof VectorMap>> = {},
): ComponentProps<typeof VectorMap> => ({
  basemap: { basePath: '/api/geo', available: true },
  pins: samplePins,
  routes: sampleRoutes,
  ariaLabel: 'Route map',
  loadEngine,
  checkWebGL: () => true,
  ...props,
});

/** The map over `fake` once its engine made it, and what tells it of an event of the engine's. */
async function mountMap(
  fake: ReturnType<typeof createFakeEngine>,
  props: Partial<ComponentProps<typeof VectorMap>> = {},
) {
  const rendered = render(VectorMap, { props: mapProps(async () => fake.engine, props) });
  await waitFor(() => {
    expect(fake.maps).toHaveLength(1);
  });
  const rec = fake.maps[0];
  if (!rec) throw new Error('expected fake map');
  const emit = (name: 'load' | 'error', event: unknown = {}): void => {
    for (const cb of rec.listeners.get(name) ?? []) cb(event);
  };
  return { rendered, rec, emit };
}

/** Gives `element` the sizes a browser would lay it out at. */
function layOut(element: HTMLElement, sizes: Record<string, number>): void {
  for (const [name, value] of Object.entries(sizes)) {
    Object.defineProperty(element, name, { configurable: true, value });
  }
}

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

  it('goes to a pin once selected unless it is well in sight, and not again when the same one is read anew', async () => {
    const { rendered, rec, emit } = await mountMap(createFakeEngine());
    emit('load');
    await waitFor(() => {
      expect(rendered.getByTestId('vector-map').dataset.ready).toBe('true');
    });
    const chosen = (): VectorMapPin[] =>
      samplePins.map((pin) => ({ ...pin, selected: pin.id === 's1' }));
    const canvas = rendered.getByTestId('vector-map-canvas');
    const tools = rendered.getByTestId('vector-map-fit').parentElement;
    if (!tools) throw new Error('expected the tools');
    for (const [where, x, y, contained, goes] of [
      ['anywhere, the map not laid out', 0, 0, true, false],
      ['the middle', 200, 150, true, false],
      ['the left edge', 40, 150, true, true],
      ['the right edge', 360, 150, true, true],
      ['the top edge', 200, 40, true, true],
      ['the bottom edge', 100, 250, true, true],
      ['behind the tools', 300, 215, true, true],
      ['beside the tools', 100, 215, true, false],
      ['at the edge of a fit', 300, 300 - 108, true, false],
      ['out of the bounds', 200, 150, false, true],
    ] as const) {
      await rendered.rerender({ pins: samplePins });
      rec.easeTo.mockClear();
      rec.pin = { x, y, contained };
      await rendered.rerender({ pins: chosen() });
      expect(rec.easeTo.mock.calls, where).toEqual(
        goes ? [[{ center: [126.978, 37.5665], duration: 250 }]] : [],
      );
      layOut(canvas, { clientWidth: 400, clientHeight: 300 });
      layOut(tools, { offsetWidth: 190, offsetLeft: 200, offsetTop: 220 });
    }
    await rendered.rerender({ pins: chosen() });
    expect(rec.easeTo).toHaveBeenCalledTimes(1);
    // A fit leaves the row of the tools free: 80 px of the map, half a pin with a gap, and
    // 8 px, so that its lowest pin (the row 'at the edge of a fit') is not gone to again.
    await fireEvent.click(rendered.getByTestId('vector-map-fit'));
    expect(rec.fitBounds.mock.lastCall?.[1]).toMatchObject({ padding: { top: 56, bottom: 108 } });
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
