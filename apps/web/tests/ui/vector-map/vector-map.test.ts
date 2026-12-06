import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import VectorMap from '$lib/components/vector-map/VectorMap.svelte';
import type { LoadedMapEngine } from '$lib/components/vector-map/map-engine.ts';
import type { VectorMapPin, VectorMapRoute } from '$lib/components/vector-map/types.ts';

type SpyFn = ReturnType<typeof vi.fn<(...args: unknown[]) => void>>;

interface FakeMapRecord {
  options: Record<string, unknown>;
  listeners: Map<string, ((event: unknown) => void)[]>;
  setData: SpyFn;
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
        setData: vi.fn(),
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
    constructor(url: string) {
      this.url = url;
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

  const engine = {
    maplibregl: { Map: FakeMap, Marker: FakeMarker },
    pmtiles: { FetchSource: FakeFetchSource, PMTiles: FakePMTiles },
  } as unknown as LoadedMapEngine;

  return { engine, maps, removedMarkers };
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
});
