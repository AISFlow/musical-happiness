/**
 * Pure runtime MapLibre GL `style.json` generator with strict origin lockdown.
 *
 * Constructs every `pmtiles://`, glyph PBF, and sprite URL dynamically from
 * `ClientConfig.mapBasePath` (same-origin `/api/geo` or `/tiles`, or an explicit
 * operator-configured HTTPS basemap origin such as `https://maps.fvoci.com`) so zero
 * hostnames are baked at build time and zero unauthorized third-party requests leave the app.
 */
import type { RequestParameters, StyleSpecification } from 'maplibre-gl';

import { resolveMapPalette } from './map-colors.ts';
import type { MapPalette, MapShareAuth, MapTheme } from './types.ts';

// MapLibre's RequestParameters.d.ts omits 'omit', though makeFetchRequest forwards
// `credentials` straight to `new Request(url, { credentials })` (standard RequestCredentials).
const OMIT_CREDENTIALS = 'omit' as unknown as RequestParameters['credentials'];

export interface BasemapStyleInput {
  /** Active page origin (`window.location.origin`), e.g. `https://app.example.com`. */
  origin: string;
  /** Runtime basemap prefix or explicit HTTPS origin from `ClientConfig.mapBasePath`. */
  basePath: string;
  /** Active UI color theme (`light` or `dark`). */
  theme: MapTheme;
  /** Optional public-link auth attached when viewing a shared board or trip. */
  shareAuth?: MapShareAuth | undefined;
  /** Optional pre-resolved palette override (primarily for deterministic unit tests). */
  palette?: MapPalette | undefined;
}

export interface BasemapUrls {
  /** Direct HTTP URL of the PMTiles archive (`${root}/planet.pmtiles...`). */
  archiveHttpUrl: string;
  /** PMTiles protocol source URL (`pmtiles://${root}/planet.pmtiles...`). */
  pmtilesUrl: string;
  /** Glyph PBF template (`${root}/fonts/{fontstack}/{range}.pbf...`). */
  glyphsUrl: string;
  /** Theme-matched sprite base URL (`${root}/sprites/${theme}`). */
  spriteUrl: string;
}

function hasForbiddenBaseChars(value: string): boolean {
  if (/[?#\\\s]/.test(value)) return true;
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
}

function isLoopbackHostname(hostname: string): boolean {
  return hostname === '127.0.0.1' || hostname === 'localhost';
}

function isPolicyOrigin(origin: string): boolean {
  return /^https?:\/\/[A-Za-z0-9.:-]+$/.test(origin);
}

function decodeSegmentForCheck(segment: string): string | undefined {
  try {
    return decodeURIComponent(segment);
  } catch {
    return undefined;
  }
}

function hasInvalidPathSegments(path: string): boolean {
  return path
    .split('/')
    .slice(1)
    .some((part) => {
      if (part === '' || part === '.' || part === '..') return true;
      const decoded = decodeSegmentForCheck(part);
      if (decoded === undefined) return true;
      return decoded === '.' || decoded === '..' || decoded.includes('/') || decoded.includes('\\');
    });
}

function normalizeExplicitBasemapUrl(trimmed: string, raw: string): string {
  const schemeSep = trimmed.indexOf('://');
  if (schemeSep <= 0) {
    throw new Error(
      `map basePath must be a same-origin path starting with '/' or an explicit https:// URL: ${raw}`,
    );
  }
  const afterScheme = trimmed.slice(schemeSep + 3);
  const slashIdx = afterScheme.indexOf('/');
  const rawAuthority = slashIdx === -1 ? afterScheme : afterScheme.slice(0, slashIdx);
  const rawPath = slashIdx === -1 ? '' : afterScheme.slice(slashIdx);
  if (!rawAuthority) {
    throw new Error(`map basePath must name a host: ${raw}`);
  }
  if (rawAuthority.includes('@')) {
    throw new Error(`map basePath must not contain credentials: ${raw}`);
  }
  if (rawPath.includes('//')) {
    throw new Error(`map basePath contains invalid segments: ${raw}`);
  }
  const rawPathTrimmed = rawPath.endsWith('/') ? rawPath.slice(0, -1) : rawPath;
  if (rawPathTrimmed && hasInvalidPathSegments(rawPathTrimmed)) {
    throw new Error(`map basePath contains invalid segments: ${raw}`);
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch (cause) {
    throw new Error(`map basePath is not a valid URL: ${raw}`, { cause });
  }
  if (parsed.username || parsed.password) {
    throw new Error(`map basePath must not contain credentials: ${raw}`);
  }
  if (parsed.search || parsed.hash) {
    throw new Error(`map basePath must not contain query or fragment: ${raw}`);
  }
  if (parsed.hostname.startsWith('[') || parsed.hostname.includes(':')) {
    throw new Error(`map basePath must not use an IPv6 literal host: ${raw}`);
  }
  const isHttps = parsed.protocol === 'https:';
  const isLoopbackHttp = parsed.protocol === 'http:' && isLoopbackHostname(parsed.hostname);
  if (!isHttps && !isLoopbackHttp) {
    throw new Error(`map basePath must use https:// (or loopback http:// for local tests): ${raw}`);
  }
  if (!isPolicyOrigin(parsed.origin)) {
    throw new Error(`map basePath names an origin CSP cannot allow: ${raw}`);
  }
  const normalizedPath = parsed.pathname.endsWith('/')
    ? parsed.pathname.slice(0, -1)
    : parsed.pathname;
  if (normalizedPath && hasInvalidPathSegments(normalizedPath)) {
    throw new Error(`map basePath contains invalid segments: ${raw}`);
  }
  return `${parsed.origin}${normalizedPath}`;
}

/**
 * Validates and normalizes `basePath` as a strict same-origin path prefix or an explicit
 * operator-configured HTTPS basemap URL (plus loopback `http://127.0.0.1` / `http://localhost`
 * for local tests). Rejects protocol-relative prefixes, IPv6 literals, non-loopback HTTP,
 * credentials, traversal (including percent-encoded dot segments), and queries.
 */
export function normalizeSameOriginBasePath(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) {
    throw new Error('map basePath must be a dedicated prefix such as /api/geo or /tiles');
  }
  if (hasForbiddenBaseChars(trimmed)) {
    throw new Error(`map basePath contains forbidden characters: ${raw}`);
  }
  if (trimmed.startsWith('/')) {
    if (trimmed.startsWith('//')) {
      throw new Error(`map basePath must not be protocol-relative: ${raw}`);
    }
    if (trimmed.includes('//')) {
      throw new Error(`map basePath contains invalid segments: ${raw}`);
    }
    const normalized = trimmed.endsWith('/') ? trimmed.slice(0, -1) : trimmed;
    if (!normalized) {
      throw new Error('map basePath must be a dedicated prefix such as /api/geo or /tiles');
    }
    if (hasInvalidPathSegments(normalized)) {
      throw new Error(`map basePath contains invalid segments: ${raw}`);
    }
    return normalized;
  }
  return normalizeExplicitBasemapUrl(trimmed, raw);
}

function normalizeOrigin(raw: string): string {
  const parsed = new URL(raw);
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    throw new Error(`unsupported map origin protocol: ${parsed.protocol}`);
  }
  return parsed.origin;
}

function usesServerGeoAuth(normalizedBasePath: string): boolean {
  return (
    normalizedBasePath.startsWith('/') &&
    (normalizedBasePath === '/api/geo' || normalizedBasePath.endsWith('/api/geo'))
  );
}

function shareQuerySuffix(normalizedBasePath: string, shareAuth: MapShareAuth | undefined): string {
  if (!usesServerGeoAuth(normalizedBasePath) || !shareAuth?.containerId || !shareAuth.readToken) {
    return '';
  }
  const params = new URLSearchParams({
    share: shareAuth.containerId,
    readToken: shareAuth.readToken,
  });
  return `?${params.toString()}`;
}

/** Computes basemap asset URLs for PMTiles, glyphs, and sprites from same-origin or explicit HTTPS basePath. */
export function buildBasemapUrls(input: Omit<BasemapStyleInput, 'palette'>): BasemapUrls {
  const origin = normalizeOrigin(input.origin);
  const basePath = normalizeSameOriginBasePath(input.basePath);
  const query = shareQuerySuffix(basePath, input.shareAuth);
  const root = basePath.startsWith('/')
    ? new URL(`${basePath}/`, origin).href.replace(/\/$/, '')
    : basePath;
  const archiveHttpUrl = `${root}/planet.pmtiles${query}`;
  return {
    archiveHttpUrl,
    pmtilesUrl: `pmtiles://${archiveHttpUrl}`,
    glyphsUrl: `${root}/fonts/{fontstack}/{range}.pbf${query}`,
    spriteUrl: `${root}/sprites/${input.theme}`,
  };
}

/**
 * Defense-in-depth `transformRequest` guard locking requests to `origin` (with
 * `credentials: 'same-origin'`) plus the single configured cross-origin basemap prefix
 * (always with `credentials: 'omit'`, never sending cookies or share tokens cross-origin).
 */
export function createSameOriginTransformRequest(
  origin: string,
  basePath: string,
  shareAuth?: MapShareAuth,
): (url: string) => { url: string; credentials?: RequestParameters['credentials'] } {
  const safeOrigin = normalizeOrigin(origin);
  const normalizedBasePath = normalizeSameOriginBasePath(basePath);
  const isAbsoluteBase = !normalizedBasePath.startsWith('/');
  const root = isAbsoluteBase
    ? normalizedBasePath
    : new URL(`${normalizedBasePath}/`, safeOrigin).href.replace(/\/$/, '');
  const basemapOrigin = isAbsoluteBase ? new URL(normalizedBasePath).origin : safeOrigin;
  const basemapPrefix = `${root}/`;
  const isCrossOrigin = basemapOrigin !== safeOrigin;
  const serverShareAuth = usesServerGeoAuth(normalizedBasePath) ? shareAuth : undefined;
  return (rawUrl: string) => {
    if (rawUrl.startsWith('blob:')) {
      return { url: rawUrl };
    }
    if (rawUrl.startsWith('pmtiles://')) {
      let inner: URL;
      try {
        inner = new URL(rawUrl.slice('pmtiles://'.length));
      } catch (cause) {
        throw new Error(`Blocked cross-origin vector map request: ${rawUrl}`, { cause });
      }
      if (
        (inner.protocol === 'http:' || inner.protocol === 'https:') &&
        (inner.origin === safeOrigin ||
          (isCrossOrigin && inner.origin === basemapOrigin && inner.href.startsWith(basemapPrefix)))
      ) {
        return { url: rawUrl };
      }
      throw new Error(`Blocked cross-origin vector map request: ${inner.origin}`);
    }
    const parsed = new URL(rawUrl, safeOrigin);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      throw new Error(`Blocked cross-origin vector map request: ${parsed.origin}`);
    }
    if (parsed.origin === safeOrigin) {
      if (serverShareAuth && parsed.href.startsWith(basemapPrefix)) {
        if (!parsed.searchParams.has('share')) {
          parsed.searchParams.set('share', serverShareAuth.containerId);
        }
        if (!parsed.searchParams.has('readToken')) {
          parsed.searchParams.set('readToken', serverShareAuth.readToken);
        }
      }
      return { url: parsed.href, credentials: 'same-origin' };
    }
    if (isCrossOrigin && parsed.origin === basemapOrigin && parsed.href.startsWith(basemapPrefix)) {
      return { url: parsed.href, credentials: OMIT_CREDENTIALS };
    }
    throw new Error(`Blocked cross-origin vector map request: ${parsed.origin}`);
  };
}

function basemapLayers(colors: MapPalette): StyleSpecification['layers'] {
  return [
    { id: 'background', type: 'background', paint: { 'background-color': colors.background } },
    {
      id: 'water',
      type: 'fill',
      source: 'basemap',
      'source-layer': 'water',
      paint: { 'fill-color': colors.water },
    },
    {
      id: 'earth',
      type: 'fill',
      source: 'basemap',
      'source-layer': 'earth',
      paint: { 'fill-color': colors.earth },
    },
    {
      id: 'landuse-park',
      type: 'fill',
      source: 'basemap',
      'source-layer': 'landuse',
      filter: ['in', ['get', 'kind'], ['literal', ['park', 'forest', 'garden', 'nature_reserve']]],
      paint: { 'fill-color': colors.park, 'fill-opacity': 0.8 },
    },
    {
      id: 'buildings',
      type: 'fill',
      source: 'basemap',
      'source-layer': 'buildings',
      minzoom: 12,
      paint: { 'fill-color': colors.building, 'fill-opacity': 0.55 },
    },
    {
      id: 'boundaries',
      type: 'line',
      source: 'basemap',
      'source-layer': 'boundaries',
      paint: { 'line-color': colors.boundary, 'line-width': 1, 'line-dasharray': [3, 2] },
    },
    {
      id: 'roads-minor',
      type: 'line',
      source: 'basemap',
      'source-layer': 'roads',
      filter: ['!=', ['get', 'kind'], 'highway'],
      paint: { 'line-color': colors.roadMinor, 'line-width': 1.25 },
    },
    {
      id: 'roads-major',
      type: 'line',
      source: 'basemap',
      'source-layer': 'roads',
      filter: ['==', ['get', 'kind'], 'highway'],
      paint: { 'line-color': colors.roadMajor, 'line-width': 2.2 },
    },
    {
      id: 'places-labels',
      type: 'symbol',
      source: 'basemap',
      'source-layer': 'places',
      layout: {
        'text-field': ['coalesce', ['get', 'name:ko'], ['get', 'name']],
        'text-font': ['Noto Sans Regular'],
        'text-size': 12,
        'text-anchor': 'top',
        'text-offset': [0, 0.5],
      },
      paint: {
        'text-color': colors.labelText,
        'text-halo-color': colors.labelHalo,
        'text-halo-width': 1.5,
      },
    },
  ];
}

function routeLayers(colors: MapPalette): StyleSpecification['layers'] {
  return [
    {
      id: 'fvoci-route-casing',
      type: 'line',
      source: 'fvoci-routes',
      layout: { 'line-cap': 'round', 'line-join': 'round' },
      paint: { 'line-color': colors.routeCasing, 'line-width': 5.5, 'line-opacity': 0.85 },
    },
    {
      id: 'fvoci-route-solid',
      type: 'line',
      source: 'fvoci-routes',
      filter: ['!=', ['get', 'dashed'], true],
      layout: { 'line-cap': 'round', 'line-join': 'round' },
      paint: { 'line-color': colors.routeLine, 'line-width': 3.25, 'line-opacity': 0.9 },
    },
    {
      id: 'fvoci-route-dashed',
      type: 'line',
      source: 'fvoci-routes',
      filter: ['==', ['get', 'dashed'], true],
      layout: { 'line-cap': 'round', 'line-join': 'round' },
      paint: {
        'line-color': colors.routeLine,
        'line-width': 3,
        'line-dasharray': [2.5, 2],
        'line-opacity': 0.85,
      },
    },
  ];
}

/**
 * Constructs a complete MapLibre GL v8 `StyleSpecification` styled with `fvoci` design tokens
 * over Protomaps v4 vector layers plus an empty GeoJSON route overlay source (`fvoci-routes`).
 */
export function buildVectorMapStyle(input: BasemapStyleInput): StyleSpecification {
  const urls = buildBasemapUrls(input);
  const colors = input.palette ?? resolveMapPalette(input.theme);

  return {
    version: 8,
    name: `fvoci-${input.theme}`,
    glyphs: urls.glyphsUrl,
    sprite: urls.spriteUrl,
    sources: {
      basemap: { type: 'vector', url: urls.pmtilesUrl },
      'fvoci-routes': {
        type: 'geojson',
        data: { type: 'FeatureCollection', features: [] },
      },
    },
    layers: [...basemapLayers(colors), ...routeLayers(colors)],
  };
}
