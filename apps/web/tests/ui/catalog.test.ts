import { describe, expect, it } from 'vitest';

import type { CatalogEntry } from '$lib/state/catalog-types.ts';

import {
  appendPage,
  appleMapsUrl,
  barShares,
  createRequestOf,
  draftOf,
  filtering,
  googleMapsUrl,
  matchesQuery,
  NO_FILTERS,
  patchRequestOf,
  queryOf,
  recentYears,
  starsNumber,
  starsText,
  tagsOf,
} from '$lib/features/catalog/catalog.ts';

function entry(change: Partial<CatalogEntry> = {}): CatalogEntry {
  return {
    id: 'e1',
    workspaceId: 'w',
    catalogId: 'c',
    title: 'Onion',
    subtitle: '',
    ratingHalf: 9,
    oneLiner: 'Bread and coffee',
    notes: '',
    experiencedOn: '2026-03-04',
    tags: ['coffee', 'seoul'],
    lat: 37.5776,
    lng: 126.9866,
    placeName: 'Onion Anguk',
    formattedAddress: '',
    region: 'Jongno',
    countryCode: 'KR',
    mapsUrl: '',
    cover: null,
    createdBy: 'u',
    createdAt: 1,
    updatedAt: 1,
    ...change,
  };
}

describe('stars', () => {
  it('writes halves and whole stars', () => {
    expect(starsText(9)).toBe('★★★★½');
    expect(starsText(10)).toBe('★★★★★');
    expect(starsText(1)).toBe('½');
    expect(starsText(null)).toBe('');
    expect(starsNumber(7)).toBe('3.5');
  });
});

describe('queryOf', () => {
  it('narrows only by what is set', () => {
    expect(queryOf(undefined, NO_FILTERS, 'gallery')).toEqual({
      catalogId: undefined,
      minRating: undefined,
      tag: undefined,
      year: undefined,
      hasLocation: undefined,
      q: undefined,
      limit: 48,
    });
    expect(filtering(NO_FILTERS)).toBe(false);
  });

  it('reads stars, a tag without #, a year and the map', () => {
    const filters = {
      q: ' ramen ',
      minRatingHalf: 7,
      tag: '#seoul',
      year: 2025,
      placedOnly: false,
    };
    expect(queryOf('c', filters, 'map')).toEqual({
      catalogId: 'c',
      minRating: 3.5,
      tag: 'seoul',
      year: 2025,
      hasLocation: true,
      q: 'ramen',
      limit: 500,
    });
    expect(filtering(filters)).toBe(true);
  });
});

describe('tagsOf', () => {
  it('splits, strips # and keeps each tag once, at most ten', () => {
    expect(tagsOf('#coffee, seoul  #coffee')).toEqual(['coffee', 'seoul']);
    const many = Array.from({ length: 12 }, (_, index) => `t${String(index)}`).join(' ');
    expect(tagsOf(many)).toHaveLength(10);
    expect(tagsOf('x'.repeat(41))).toEqual([]);
  });
});

describe('the form', () => {
  it('records what it holds, the place read from its text', () => {
    const draft = { ...draftOf(undefined, 'c'), title: ' Fuglen ', locationText: '35.6, 139.7' };
    expect(createRequestOf(draft)).toMatchObject({
      title: 'Fuglen',
      ratingHalf: null,
      tags: [],
      locationText: '35.6, 139.7',
    });
  });

  it('changes only what differs, and takes a rating away', () => {
    const shown = entry();
    const draft = draftOf(shown, 'c');
    expect(patchRequestOf(shown, draft)).toEqual({});
    expect(patchRequestOf(shown, { ...draft, ratingHalf: 0, tags: 'coffee' })).toEqual({
      ratingHalf: null,
      tags: ['coffee'],
    });
    expect(patchRequestOf(shown, { ...draft, clearPlace: true })).toEqual({ locationText: '' });
    const moved = { ...draft, clearPlace: true, locationText: '35.6, 139.7' };
    expect(patchRequestOf(shown, moved)).toEqual({ locationText: '35.6, 139.7' });
  });
});

describe('map links', () => {
  it('open the place in Google Maps and Apple Maps', () => {
    const at = { ...entry(), lat: 37.5776, lng: 126.9866 };
    expect(googleMapsUrl(at)).toBe(
      'https://www.google.com/maps/search/?api=1&query=37.5776%2C126.9866',
    );
    expect(appleMapsUrl(at)).toBe('https://maps.apple.com/?ll=37.5776%2C126.9866&q=Onion+Anguk');
  });
});

describe('pages and bars', () => {
  it('appends a page without repeating an entry', () => {
    const one = entry();
    const two = entry({ id: 'e2' });
    expect(appendPage([one], [one, two]).map((shown) => shown.id)).toEqual(['e1', 'e2']);
  });

  it('shares bars of the largest count', () => {
    expect(barShares([0, 2, 4])).toEqual([0, 50, 100]);
    expect(barShares([0, 0])).toEqual([0, 0]);
  });

  it('offers this year and the nine before it', () => {
    expect(recentYears(new Date(2026, 5, 1))).toEqual([
      2026, 2025, 2024, 2023, 2022, 2021, 2020, 2019, 2018, 2017,
    ]);
  });
});

describe('matchesQuery', () => {
  it('checks catalog, rating, tag, year, placement, and search words', () => {
    const item = entry();
    expect(matchesQuery(item, {})).toBe(true);
    expect(matchesQuery(item, { catalogId: 'c' })).toBe(true);
    expect(matchesQuery(item, { catalogId: 'other' })).toBe(false);
    expect(matchesQuery(item, { minRating: 4.5 })).toBe(true);
    expect(matchesQuery(item, { minRating: 5 })).toBe(false);
    expect(matchesQuery(item, { tag: '#coffee' })).toBe(true);
    expect(matchesQuery(item, { tag: 'ramen' })).toBe(false);
    expect(matchesQuery(item, { year: 2026 })).toBe(true);
    expect(matchesQuery(item, { year: 2025 })).toBe(false);
    expect(matchesQuery(item, { hasLocation: true })).toBe(true);
    expect(matchesQuery(entry({ lat: null, lng: null }), { hasLocation: true })).toBe(false);
    expect(matchesQuery(item, { q: 'onion jongno' })).toBe(true);
    expect(matchesQuery(item, { q: 'onion tokyo' })).toBe(false);
  });
});
