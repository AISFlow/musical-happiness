import { describe, expect, it } from 'vitest';

import {
  appleMapsUrl,
  googleDirectionsUrl,
  googlePlaceUrl,
  googleRouteUrl,
  isKorea,
  kakaoMapUrl,
  naverMapUrl,
} from '../../src/lib/logic/trip-links.ts';
import { parseLocationText } from '../../src/lib/logic/trip-location.ts';

describe('a pasted Google Maps link', () => {
  it('reads the place of a /place/ link from its !3d!4d pair before the camera', () => {
    const url =
      'https://www.google.com/maps/place/Sample+Lookout/@36.0000,-112.0000,14z/data=!3m1!4b1!4m6!3m5!1s0x0:0x1!8m2!3d36.1069!4d-112.1129';
    expect(parseLocationText(url)).toEqual({
      lat: 36.1069,
      lng: -112.1129,
      label: 'Sample Lookout',
      source: 'google_maps_url',
    });
  });

  it('reads the camera (@lat,lng,zoom) when nothing else names the place', () => {
    const found = parseLocationText('https://www.google.com/maps/@33.4996,126.5312,12z');
    expect(found?.lat).toBe(33.4996);
    expect(found?.lng).toBe(126.5312);
    expect(found?.source).toBe('google_maps_url');
  });

  it('reads coordinates in ?q= and a name in ?q= as the label', () => {
    expect(parseLocationText('https://maps.google.com/?q=35.6586,139.7454')).toMatchObject({
      lat: 35.6586,
      lng: 139.7454,
      label: null,
    });
    expect(
      parseLocationText(
        'https://www.google.com/maps/search/?api=1&query=37.5,127.0&q=Made%20Up%20Cafe',
      ),
    ).toMatchObject({ lat: 37.5, lng: 127, label: 'Made Up Cafe' });
  });

  it('refuses coordinates out of range', () => {
    expect(parseLocationText('https://www.google.com/maps/@95.0,10.0,10z')).toBeUndefined();
  });
});

describe('a pasted Apple Maps link', () => {
  it('reads ll= and the name of q=', () => {
    expect(
      parseLocationText('https://maps.apple.com/?ll=34.0007,-118.8059&q=Sample%20Beach'),
    ).toEqual({
      lat: 34.0007,
      lng: -118.8059,
      label: 'Sample Beach',
      source: 'apple_maps_url',
    });
  });
});

describe('pasted coordinates', () => {
  it('reads a decimal pair with a comma or a space', () => {
    expect(parseLocationText('36.1069, -112.1129')).toMatchObject({
      lat: 36.1069,
      lng: -112.1129,
      source: 'decimal_coords',
    });
    expect(parseLocationText('-33.8568 151.2153')).toMatchObject({ lat: -33.8568, lng: 151.2153 });
  });

  it('reads degrees, minutes and seconds with their hemispheres', () => {
    const found = parseLocationText(`36°06'25"N 112°06'46"W`);
    expect(found?.source).toBe('dms_coords');
    expect(found?.lat).toBeCloseTo(36.10694, 4);
    expect(found?.lng).toBeCloseTo(-112.11278, 4);
  });

  it('reads nothing from words, half a pair, or minutes of 60', () => {
    expect(parseLocationText('a café somewhere')).toBeUndefined();
    expect(parseLocationText('36.1')).toBeUndefined();
    expect(parseLocationText(`36°60'00"N 112°00'00"W`)).toBeUndefined();
    expect(parseLocationText('   ')).toBeUndefined();
  });
});

describe('links to map apps', () => {
  const place = { lat: 37.579617, lng: 126.977041, label: 'Sample Palace' };

  it('routes through the day in order, with waypoints and the travel mode', () => {
    const url = new URL(
      googleRouteUrl(
        [place, { label: 'Made Up Market' }, { lat: 37.5512, lng: 126.9882 }],
        'drive',
      ) ?? '',
    );
    expect(url.origin + url.pathname).toBe('https://www.google.com/maps/dir/');
    expect(url.searchParams.get('origin')).toBe('37.579617,126.977041');
    expect(url.searchParams.get('waypoints')).toBe('Made Up Market');
    expect(url.searchParams.get('destination')).toBe('37.551200,126.988200');
    expect(url.searchParams.get('travelmode')).toBe('driving');
    expect(googleRouteUrl([place])).toBeUndefined();
  });

  it('opens one place in Google, Apple, Naver and Kakao', () => {
    expect(googlePlaceUrl({ ...place, googlePlaceId: 'synthetic-id' })).toContain(
      'query_place_id=synthetic-id',
    );
    expect(new URL(googleDirectionsUrl(place, 'walk') ?? '').searchParams.get('travelmode')).toBe(
      'walking',
    );
    expect(new URL(appleMapsUrl(place) ?? '').searchParams.get('ll')).toBe('37.579617,126.977041');
    expect(naverMapUrl(place)).toBe(
      `https://map.naver.com/p/search/${encodeURIComponent('Sample Palace')}`,
    );
    expect(kakaoMapUrl(place)).toBe(
      `https://map.kakao.com/link/map/${encodeURIComponent('Sample Palace')},37.579617,126.977041`,
    );
    expect(googleDirectionsUrl({})).toBeUndefined();
  });

  it('offers the Korean apps only for a place in Korea', () => {
    expect(isKorea('kr')).toBe(true);
    expect(isKorea('JP')).toBe(false);
    expect(isKorea(null)).toBe(false);
  });
});
