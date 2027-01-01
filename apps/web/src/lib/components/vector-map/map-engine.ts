/**
 * Lazy loader and deterministic WebGL lifecycle adapter for MapLibre GL + PMTiles.
 *
 * `maplibre-gl`, its CSS, its same-origin Web Worker URL, and `pmtiles` are imported
 * exclusively via dynamic `import()` inside `loadMapEngine()`, guaranteeing `+0 B`
 * impact on every non-map entry chunk.
 */
import type * as maplibregl from 'maplibre-gl';
import type * as pmtilesModule from 'pmtiles';

import {
  buildBasemapUrls,
  buildVectorMapStyle,
  createSameOriginTransformRequest,
} from './map-style.ts';
import type { MapTheme, VectorBasemapConfig, VectorMapPin, VectorMapRoute } from './types.ts';

export interface LoadedMapEngine {
  maplibregl: typeof maplibregl;
  pmtiles: typeof pmtilesModule;
  /** Registered PMTiles protocol instance (populated by `loadMapEngine()`, injectable in tests). */
  protocol?: Pick<pmtilesModule.Protocol, 'get' | 'add'> | undefined;
}

let enginePromise: Promise<LoadedMapEngine> | undefined;
let protocolInstance: pmtilesModule.Protocol | undefined;

/** Checks whether the current browser context can create a WebGL rendering context. */
export function supportsWebGL(): boolean {
  if (typeof document === 'undefined') return false;
  try {
    const canvas = document.createElement('canvas');
    const gl =
      canvas.getContext('webgl2') ??
      canvas.getContext('webgl') ??
      canvas.getContext('experimental-webgl');
    if (!gl) return false;
    const ext = (gl as WebGLRenderingContext).getExtension('WEBGL_lose_context');
    ext?.loseContext();
    return true;
  } catch {
    return false;
  }
}

const DEFAULT_IDEOGRAPH_FONT_FAMILY = "'Noto Sans KR', sans-serif";
const FONT_WARMUP_TIMEOUT_MS = 500;

/** Reads the locale-ordered `--font-sans-stack` so CJK map labels match the document script. */
export function localIdeographFontFamily(): string {
  if (typeof document === 'undefined' || typeof getComputedStyle !== 'function') {
    return DEFAULT_IDEOGRAPH_FONT_FAMILY;
  }
  const stack = getComputedStyle(document.documentElement)
    .getPropertyValue('--font-sans-stack')
    .trim();
  return stack || DEFAULT_IDEOGRAPH_FONT_FAMILY;
}

/** Best-effort bounded web-font warm-up so MapLibre does not cache missing CJK fallback glyphs. */
export async function warmIdeographFont(family: string): Promise<void> {
  if (typeof document === 'undefined') return;
  const fonts = document.fonts as FontFaceSet | undefined;
  if (!fonts || typeof fonts.load !== 'function') return;
  const lang = document.documentElement.lang.trim().toLowerCase();
  const sample = lang.startsWith('ja') ? 'あ漢' : lang.startsWith('zh') ? '漢' : '한';
  let timer: ReturnType<typeof setTimeout> | undefined;
  const attempt = (weight: 400 | 600): Promise<unknown> => {
    try {
      // dropped: best-effort font warm-up falls back cleanly to system glyphs if font load fails
      return Promise.resolve(fonts.load(`${weight} 16px ${family}`, sample)).catch(() => undefined);
    } catch {
      return Promise.resolve(undefined);
    }
  };
  try {
    const timeout = new Promise<void>((resolve) => {
      timer = setTimeout(resolve, FONT_WARMUP_TIMEOUT_MS);
    });
    await Promise.race([Promise.all([attempt(400), attempt(600)]), timeout]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

/**
 * Dynamically loads MapLibre GL, its CSS, its same-origin worker script, and PMTiles
 * on demand, registering the `pmtiles://` protocol once globally.
 */
export async function loadMapEngine(): Promise<LoadedMapEngine> {
  const fontReady = warmIdeographFont(localIdeographFontFamily());
  if (!enginePromise) {
    enginePromise = (async () => {
      const [mlMod, workerMod, pmMod] = await Promise.all([
        import('maplibre-gl'),
        import('maplibre-gl/dist/maplibre-gl-worker.mjs?url'),
        import('pmtiles'),
        import('maplibre-gl/dist/maplibre-gl.css'),
      ]);
      const ml = mlMod;
      if (typeof workerMod.default === 'string' && workerMod.default.length > 0) {
        ml.setWorkerUrl(workerMod.default);
      }
      if (!protocolInstance) {
        protocolInstance = new pmMod.Protocol({ metadata: false });
        ml.addProtocol('pmtiles', protocolInstance.tile);
      }
      return { maplibregl: ml, pmtiles: pmMod, protocol: protocolInstance };
    })();
    enginePromise.catch(() => {
      enginePromise = undefined;
    });
  }
  const [engine] = await Promise.all([enginePromise, fontReady]);
  return engine;
}

type FetchSourceCredentials = ConstructorParameters<typeof pmtilesModule.FetchSource>[2];

/** Selects `'same-origin'` for same-origin archives and `'omit'` for explicit cross-origin basemap hosts. */
export function archiveCredentials(archiveHttpUrl: string, origin?: string): RequestCredentials {
  const pageOrigin =
    origin ??
    (typeof window !== 'undefined' && window.location.origin ? window.location.origin : '');
  if (!pageOrigin || pageOrigin === 'null') {
    return archiveHttpUrl.startsWith('/') ? 'same-origin' : 'omit';
  }
  try {
    const safeOrigin = new URL(pageOrigin).origin;
    if (safeOrigin === 'null') {
      return archiveHttpUrl.startsWith('/') ? 'same-origin' : 'omit';
    }
    return new URL(archiveHttpUrl, safeOrigin).origin === safeOrigin ? 'same-origin' : 'omit';
  } catch {
    return 'omit';
  }
}

/** Ensures a `FetchSource` with origin-appropriate credentials is registered for `archiveHttpUrl`. */
export function registerArchiveSource(
  engine: LoadedMapEngine,
  archiveHttpUrl: string,
  origin?: string,
): void {
  const protocol = engine.protocol ?? protocolInstance;
  if (!protocol) return;
  if (!protocol.get(archiveHttpUrl)) {
    // pmtiles's FetchSource.d.ts omits 'omit', though FetchSource forwards credentials straight to fetch().
    const credentials = archiveCredentials(
      archiveHttpUrl,
      origin,
    ) as unknown as FetchSourceCredentials;
    const source = new engine.pmtiles.FetchSource(archiveHttpUrl, new Headers(), credentials);
    protocol.add(new engine.pmtiles.PMTiles(source));
  }
}

/** Replaces a cached `PMTiles` entry so a transient header error does not poison retries. */
export function resetArchiveSource(
  engine: LoadedMapEngine,
  archiveHttpUrl: string,
  origin?: string,
): void {
  const protocol = engine.protocol ?? protocolInstance;
  if (!protocol) return;
  const credentials = archiveCredentials(
    archiveHttpUrl,
    origin,
  ) as unknown as FetchSourceCredentials;
  const source = new engine.pmtiles.FetchSource(archiveHttpUrl, new Headers(), credentials);
  protocol.add(new engine.pmtiles.PMTiles(source));
}

/** Converts `VectorMapRoute[]` into a GeoJSON FeatureCollection for the `fvoci-routes` source. */
export function routesToGeoJson(
  routes: readonly VectorMapRoute[],
): GeoJSON.FeatureCollection<GeoJSON.LineString> {
  return {
    type: 'FeatureCollection',
    features: routes
      .filter((route) => route.points.length >= 2)
      .map((route) => ({
        type: 'Feature' as const,
        properties: {
          id: route.id,
          dashed: Boolean(route.dashed),
          label: route.label ?? '',
        },
        geometry: {
          type: 'LineString' as const,
          coordinates: route.points.map((point) => [point.lng, point.lat]),
        },
      })),
  };
}

/**
 * Computes initial center/zoom or bounds covering all pins and route vertices,
 * using the shortest eastward longitude span across the antimeridian when needed.
 */
export function computeBounds(
  pins: readonly VectorMapPin[],
  routes: readonly VectorMapRoute[],
): [[number, number], [number, number]] | undefined {
  const lngs: number[] = [];
  let minLat = Infinity;
  let maxLat = -Infinity;

  const include = (lat: number, lng: number): void => {
    if (!Number.isFinite(lat) || !Number.isFinite(lng)) return;
    lngs.push(lng);
    if (lat < minLat) minLat = lat;
    if (lat > maxLat) maxLat = lat;
  };

  for (const pin of pins) include(pin.lat, pin.lng);
  for (const route of routes) {
    for (const pt of route.points) include(pt.lat, pt.lng);
  }
  if (lngs.length === 0) return undefined;

  const normalized = lngs
    .map((lng) => {
      const wrapped = ((((lng + 180) % 360) + 360) % 360) - 180;
      return wrapped === -180 && lng > 0 ? 180 : wrapped;
    })
    .sort((a, b) => a - b);

  const first = normalized[0] ?? 0;
  const last = normalized.at(-1) ?? 0;
  let widestGap = first + 360 - last;
  let minLng = first;
  let maxLng = last;

  for (let i = 1; i < normalized.length; i += 1) {
    const prev = normalized[i - 1] ?? 0;
    const curr = normalized[i] ?? 0;
    const gap = curr - prev;
    if (gap > widestGap) {
      widestGap = gap;
      minLng = curr;
      maxLng = prev + 360;
    }
  }

  return [
    [minLng, minLat],
    [maxLng, maxLat],
  ];
}

/** Where the map is first drawn, before it is fitted: the middle of what it shows, or the world. */
export function initialView(
  pins: readonly VectorMapPin[],
  routes: readonly VectorMapRoute[],
): Pick<CreateMapInstanceOptions, 'initialCenter' | 'initialZoom'> {
  const bounds = computeBounds(pins, routes);
  if (!bounds) return { initialCenter: [126.978, 37.5665], initialZoom: 2 };
  const rawLng = (bounds[0][0] + bounds[1][0]) / 2;
  const centerLng = rawLng > 180 ? rawLng - 360 : rawLng;
  return { initialCenter: [centerLng, (bounds[0][1] + bounds[1][1]) / 2], initialZoom: 10 };
}

export interface CreateMapInstanceOptions {
  engine: LoadedMapEngine;
  container: HTMLElement;
  origin: string;
  basemap: VectorBasemapConfig;
  theme: MapTheme;
  initialCenter: [number, number];
  initialZoom: number;
  pitch3d: boolean;
}

/** Creates a MapLibre GL `Map` instance locked strictly to same-origin basemap assets. */
export function createMapInstance(options: CreateMapInstanceOptions): maplibregl.Map {
  const urls = buildBasemapUrls({
    origin: options.origin,
    basePath: options.basemap.basePath,
    theme: options.theme,
    shareAuth: options.basemap.shareAuth,
  });
  registerArchiveSource(options.engine, urls.archiveHttpUrl, options.origin);

  const style = buildVectorMapStyle({
    origin: options.origin,
    basePath: options.basemap.basePath,
    theme: options.theme,
    shareAuth: options.basemap.shareAuth,
  });

  return new options.engine.maplibregl.Map({
    container: options.container,
    style,
    center: options.initialCenter,
    zoom: options.initialZoom,
    pitch: options.pitch3d ? 45 : 0,
    attributionControl: false,
    validateStyle: true,
    localIdeographFontFamily: localIdeographFontFamily(),
    transformRequest: createSameOriginTransformRequest(
      options.origin,
      options.basemap.basePath,
      options.basemap.shareAuth,
    ),
  });
}

/** The link the basemap is read by; none unless it is whole. */
export function shareAuthOf({ shareAuth }: VectorBasemapConfig): VectorBasemapConfig['shareAuth'] {
  if (!shareAuth?.containerId || !shareAuth.readToken) return undefined;
  return { containerId: shareAuth.containerId, readToken: shareAuth.readToken };
}

interface MapEvents {
  load: () => void;
  /** A style came, with nothing on it of what was drawn over the one before. */
  styleLoad: () => void;
  /** The map or its basemap failed before it loaded: told once, and of no load after it. */
  basemapFailed: (error: unknown) => void;
  /** Any other error. */
  error: (error: unknown) => void;
}

/** Tells of a map what its engine says, until `signal` ends its mount. */
export function followMapEvents(
  instance: maplibregl.Map,
  signal: AbortSignal,
  told: MapEvents,
): void {
  let state: 'loading' | 'loaded' | 'failed' = 'loading';
  instance.on('load', () => {
    if (signal.aborted || state === 'failed') return;
    state = 'loaded';
    told.load();
  });
  instance.on('style.load', () => {
    if (!signal.aborted && state !== 'failed') told.styleLoad();
  });
  instance.on('error', (event: maplibregl.ErrorEvent & { sourceId?: string }) => {
    if (signal.aborted) return;
    const ofBasemap = event.sourceId === 'basemap' || event.sourceId === undefined;
    if (state === 'loaded' || !ofBasemap) {
      told.error(event.error);
    } else if (state === 'loading') {
      state = 'failed';
      told.basemapFailed(event.error);
    }
  });
}
