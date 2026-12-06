import { describe, expect, it } from 'vitest';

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
});
