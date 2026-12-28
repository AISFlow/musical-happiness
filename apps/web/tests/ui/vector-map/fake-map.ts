/** A stand-in for MapLibre that records what it is asked, and the map over it. */
import { render, waitFor } from '@testing-library/svelte';
import type { ComponentProps } from 'svelte';
import { expect, vi } from 'vitest';

import type { LoadedMapEngine } from '$lib/components/vector-map/map-engine.ts';
import type { VectorMapPin, VectorMapRoute } from '$lib/components/vector-map/types.ts';
import VectorMap from '$lib/components/vector-map/VectorMap.svelte';

type SpyFn = ReturnType<typeof vi.fn<(...args: unknown[]) => void>>;

export interface FakeMapRecord {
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
  /** Where the map says a pin is, by its longitude or any, and whether that is within its bounds. */
  places: Map<number | 'any', { x: number; y: number; contained: boolean }>;
}

export const newRecord = (options: Record<string, unknown>): FakeMapRecord => ({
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
  places: new Map([['any', { x: 0, y: 0, contained: true }]]),
});

export const placeOf = (rec: FakeMapRecord, [lng]: [number, number]) => {
  const place = rec.places.get(lng) ?? rec.places.get('any');
  if (!place) throw new Error('expected a place');
  return place;
};

export function createFakeEngine() {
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
      return { contains: (at: [number, number]) => placeOf(this._record, at).contained };
    }
    project(at: [number, number]) {
      return placeOf(this._record, at);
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

export const samplePins: VectorMapPin[] = [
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
export const sampleRoutes: VectorMapRoute[] = [
  {
    id: 'leg1',
    points: [
      { lat: 37.5665, lng: 126.978 },
      { lat: 35.1796, lng: 129.0756 },
    ],
  },
];

/** What every test gives the map, but for `props`. */
export const mapProps = (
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
export async function mountMap(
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
export function layOut(element: HTMLElement, sizes: Record<string, number>): void {
  for (const [name, value] of Object.entries(sizes)) {
    Object.defineProperty(element, name, { configurable: true, value });
  }
}
