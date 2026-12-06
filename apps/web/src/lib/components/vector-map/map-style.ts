/**
 * Pure runtime MapLibre GL `style.json` generator with strict same-origin guarantees.
 *
 * Constructs every `pmtiles://`, glyph PBF, and sprite URL dynamically from
 * `${origin}${basePath}/...` (driven by server `FVOCI_MAP_BASE_PATH`) so zero hostnames
 * are baked at build time and zero third-party requests can ever leave `fvoci`'s origin.
 */
import type { StyleSpecification } from 'maplibre-gl';

import { resolveMapPalette } from './map-colors.ts';
import type { MapPalette, MapShareAuth, MapTheme } from './types.ts';

export interface BasemapStyleInput {
  /** Active page origin (`window.location.origin`), e.g. `https://app.example.com`. */
  origin: string;
  /** Runtime same-origin path prefix from `ClientConfig.mapBasePath` (`/api/geo` or `/tiles`). */
  basePath: string;
  /** Active UI color theme (`light` or `dark`). */
  theme: MapTheme;
  /** Optional public-link auth attached when viewing a shared board or trip. */
  shareAuth?: MapShareAuth | undefined;
  /** Optional pre-resolved palette override (primarily for deterministic unit tests). */
  palette?: MapPalette | undefined;
}

export interface BasemapUrls {
  /** Direct HTTP URL of the PMTiles archive (`${origin}${basePath}/planet.pmtiles...`). */
  archiveHttpUrl: string;
  /** PMTiles protocol source URL (`pmtiles://${origin}${basePath}/planet.pmtiles...`). */
  pmtilesUrl: string;
  /** Glyph PBF template (`${origin}${basePath}/fonts/{fontstack}/{range}.pbf...`). */
  glyphsUrl: string;
  /** Theme-matched sprite base URL (`${origin}${basePath}/sprites/${theme}...`). */
  spriteUrl: string;
}

/**
 * Validates and normalizes `basePath` as a strict same-origin path prefix.
 * Rejects external URLs, protocol-relative prefixes, traversal segments, and queries.
 */
export function normalizeSameOriginBasePath(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed.startsWith('/') || trimmed.startsWith('//')) {
    throw new Error(`map basePath must be a same-origin path starting with '/': ${raw}`);
  }
  if (/[?#\\\s]/.test(trimmed)) {
    throw new Error(`map basePath contains forbidden characters: ${raw}`);
  }
  const normalized = trimmed.replace(/\/+$/, '');
  if (!normalized) {
    throw new Error('map basePath must be a dedicated prefix such as /api/geo or /tiles');
  }
  const segments = normalized.split('/').slice(1);
  if (segments.some((part) => part === '' || part === '.' || part === '..')) {
    throw new Error(`map basePath contains invalid segments: ${raw}`);
  }
  return normalized;
}

function normalizeOrigin(raw: string): string {
  const parsed = new URL(raw);
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    throw new Error(`unsupported map origin protocol: ${parsed.protocol}`);
  }
  return parsed.origin;
}

function usesServerGeoAuth(normalizedBasePath: string): boolean {
  return normalizedBasePath === '/api/geo' || normalizedBasePath.endsWith('/api/geo');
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

/** Computes strictly same-origin basemap asset URLs for PMTiles, glyphs, and sprites. */
export function buildBasemapUrls(input: Omit<BasemapStyleInput, 'palette'>): BasemapUrls {
  const origin = normalizeOrigin(input.origin);
  const basePath = normalizeSameOriginBasePath(input.basePath);
  const query = shareQuerySuffix(basePath, input.shareAuth);
  const root = new URL(`${basePath}/`, origin).href.replace(/\/$/, '');
  const archiveHttpUrl = `${root}/planet.pmtiles${query}`;
  return {
    archiveHttpUrl,
    pmtilesUrl: `pmtiles://${archiveHttpUrl}`,
    glyphsUrl: `${root}/fonts/{fontstack}/{range}.pbf${query}`,
    spriteUrl: `${root}/sprites/${input.theme}`,
  };
}

/**
 * Defense-in-depth `transformRequest` guard ensuring zero requests can leave `origin`
 * and attaching `share`/`readToken` only to server-authed `/api/geo` requests when shared.
 */
export function createSameOriginTransformRequest(
  origin: string,
  basePath: string,
  shareAuth?: MapShareAuth,
): (url: string) => { url: string; credentials?: 'same-origin' } {
  const safeOrigin = normalizeOrigin(origin);
  const normalizedBasePath = normalizeSameOriginBasePath(basePath);
  const safePrefix = new URL(`${normalizedBasePath}/`, safeOrigin).href;
  const serverShareAuth = usesServerGeoAuth(normalizedBasePath) ? shareAuth : undefined;
  return (rawUrl: string) => {
    if (rawUrl.startsWith('blob:') || rawUrl.startsWith(`pmtiles://${safeOrigin}/`)) {
      return { url: rawUrl };
    }
    const parsed = new URL(rawUrl, safeOrigin);
    if (parsed.origin !== safeOrigin) {
      throw new Error(`Blocked cross-origin vector map request: ${parsed.origin}`);
    }
    if (serverShareAuth && parsed.href.startsWith(safePrefix)) {
      if (!parsed.searchParams.has('share')) {
        parsed.searchParams.set('share', serverShareAuth.containerId);
      }
      if (!parsed.searchParams.has('readToken')) {
        parsed.searchParams.set('readToken', serverShareAuth.readToken);
      }
    }
    return { url: parsed.href, credentials: 'same-origin' };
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
