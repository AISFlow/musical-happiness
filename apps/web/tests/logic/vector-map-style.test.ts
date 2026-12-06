import { describe, expect, it } from 'vitest';

import { computeBounds } from '$lib/components/vector-map/map-engine.ts';
import {
  buildBasemapUrls,
  buildVectorMapStyle,
  createSameOriginTransformRequest,
  normalizeSameOriginBasePath,
} from '$lib/components/vector-map/map-style.ts';

describe('runtime same-origin vector basemap style generation', () => {
  it('constructs dynamic same-origin PMTiles, glyph, and sprite URLs for /api/geo and /tiles', () => {
    const dev = buildBasemapUrls({
      origin: 'http://localhost:8000',
      basePath: '/api/geo',
      theme: 'light',
    });
    expect(dev).toEqual({
      archiveHttpUrl: 'http://localhost:8000/api/geo/planet.pmtiles',
      pmtilesUrl: 'pmtiles://http://localhost:8000/api/geo/planet.pmtiles',
      glyphsUrl: 'http://localhost:8000/api/geo/fonts/{fontstack}/{range}.pbf',
      spriteUrl: 'http://localhost:8000/api/geo/sprites/light',
    });

    const prod = buildBasemapUrls({
      origin: 'https://app.fvoci.example',
      basePath: '/tiles/',
      theme: 'dark',
    });
    expect(prod).toEqual({
      archiveHttpUrl: 'https://app.fvoci.example/tiles/planet.pmtiles',
      pmtilesUrl: 'pmtiles://https://app.fvoci.example/tiles/planet.pmtiles',
      glyphsUrl: 'https://app.fvoci.example/tiles/fonts/{fontstack}/{range}.pbf',
      spriteUrl: 'https://app.fvoci.example/tiles/sprites/dark',
    });
  });

  it('attaches share credentials for public links while keeping sprites query-clean for transformRequest', () => {
    const shared = buildBasemapUrls({
      origin: 'https://app.fvoci.example',
      basePath: '/api/geo',
      theme: 'light',
      shareAuth: { containerId: 'b123', readToken: 'tok_abc' },
    });
    expect(shared.archiveHttpUrl).toBe(
      'https://app.fvoci.example/api/geo/planet.pmtiles?share=b123&readToken=tok_abc',
    );
    expect(shared.pmtilesUrl).toBe(
      'pmtiles://https://app.fvoci.example/api/geo/planet.pmtiles?share=b123&readToken=tok_abc',
    );
    expect(shared.glyphsUrl).toBe(
      'https://app.fvoci.example/api/geo/fonts/{fontstack}/{range}.pbf?share=b123&readToken=tok_abc',
    );
    expect(shared.spriteUrl).toBe('https://app.fvoci.example/api/geo/sprites/light');
  });

  it('rejects external origins, protocol-relative paths, traversal, and query strings in basePath', () => {
    for (const invalid of [
      '',
      '/',
      '//cdn.example.com/tiles',
      'https://cdn.example.com/tiles',
      '/api/../geo',
      '/api/geo?x=1',
      '/api/geo#frag',
      'api/geo',
    ]) {
      expect(() => normalizeSameOriginBasePath(invalid), invalid).toThrow();
    }
  });

  it('builds a complete v8 style for light and dark themes with zero external URLs', () => {
    const light = buildVectorMapStyle({
      origin: 'https://workspace.fvoci.example',
      basePath: '/tiles',
      theme: 'light',
    });
    const dark = buildVectorMapStyle({
      origin: 'https://workspace.fvoci.example',
      basePath: '/tiles',
      theme: 'dark',
    });

    expect(light.version).toBe(8);
    expect(light.name).toBe('fvoci-light');
    expect(dark.name).toBe('fvoci-dark');
    expect(light.sources.basemap).toEqual({
      type: 'vector',
      url: 'pmtiles://https://workspace.fvoci.example/tiles/planet.pmtiles',
    });
    expect(light.sources['fvoci-routes']).toBeDefined();

    // Every http(s) URL inside the serialized style must stay on workspace.fvoci.example.
    const serialized = JSON.stringify({ light, dark });
    const urls = [...serialized.matchAll(/https?:\/\/[^"\\]+/g)].map((m) => m[0]);
    expect(urls.length).toBeGreaterThan(0);
    for (const url of urls) {
      expect(new URL(url).origin).toBe('https://workspace.fvoci.example');
    }
  });

  it('enforces same-origin requests and appends shareAuth in transformRequest', () => {
    const transform = createSameOriginTransformRequest('https://app.fvoci.example', '/api/geo', {
      containerId: 't1',
      readToken: 'r9',
    });

    const sprite = transform('https://app.fvoci.example/api/geo/sprites/light@2x.png');
    expect(sprite).toEqual({
      url: 'https://app.fvoci.example/api/geo/sprites/light@2x.png?share=t1&readToken=r9',
      credentials: 'same-origin',
    });

    expect(transform('pmtiles://https://app.fvoci.example/api/geo/planet.pmtiles/0/0/0')).toEqual({
      url: 'pmtiles://https://app.fvoci.example/api/geo/planet.pmtiles/0/0/0',
    });
    expect(transform('blob:https://app.fvoci.example/abc')).toEqual({
      url: 'blob:https://app.fvoci.example/abc',
    });

    expect(() => transform('https://evil.example/tile.pbf')).toThrow(/cross-origin/i);
  });

  it('never leaks share/readToken query params onto public edge /tiles paths', () => {
    const shareAuth = { containerId: 'b123', readToken: 'secret_tok' };
    const edgeUrls = buildBasemapUrls({
      origin: 'https://app.fvoci.example',
      basePath: '/tiles',
      theme: 'light',
      shareAuth,
    });
    expect(edgeUrls.archiveHttpUrl).toBe('https://app.fvoci.example/tiles/planet.pmtiles');
    expect(edgeUrls.glyphsUrl).toBe(
      'https://app.fvoci.example/tiles/fonts/{fontstack}/{range}.pbf',
    );
    expect(edgeUrls.spriteUrl).toBe('https://app.fvoci.example/tiles/sprites/light');

    const edgeTransform = createSameOriginTransformRequest(
      'https://app.fvoci.example',
      '/tiles',
      shareAuth,
    );
    expect(edgeTransform('https://app.fvoci.example/tiles/sprites/light.json')).toEqual({
      url: 'https://app.fvoci.example/tiles/sprites/light.json',
      credentials: 'same-origin',
    });
  });

  it('normalizes percent-encoded Unicode basePath prefixes when matching safePrefix', () => {
    const shareAuth = { containerId: 'b9', readToken: 'tok9' };
    const transform = createSameOriginTransformRequest(
      'https://app.fvoci.example',
      '/지도/api/geo',
      shareAuth,
    );
    const sprite = transform('https://app.fvoci.example/지도/api/geo/sprites/light.json');
    expect(sprite).toEqual({
      url: 'https://app.fvoci.example/%EC%A7%80%EB%8F%84/api/geo/sprites/light.json?share=b9&readToken=tok9',
      credentials: 'same-origin',
    });
  });

  it('computes shortest longitude bounds across the antimeridian', () => {
    const bounds = computeBounds(
      [
        { id: 'tyo', lat: 35.6762, lng: 139.6503, label: 'Tokyo', kind: 'stop' },
        { id: 'hnl', lat: 21.3069, lng: -157.8583, label: 'Honolulu', kind: 'stop' },
      ],
      [],
    );
    expect(bounds).toBeDefined();
    if (!bounds) throw new Error('expected bounds');
    const [[minLng, minLat], [maxLng, maxLat]] = bounds;
    expect(minLat).toBeCloseTo(21.3069, 4);
    expect(maxLat).toBeCloseTo(35.6762, 4);
    expect(minLng).toBeCloseTo(139.6503, 4);
    expect(maxLng).toBeCloseTo(202.1417, 4);
    expect(maxLng - minLng).toBeCloseTo(62.4914, 3);
  });
});
