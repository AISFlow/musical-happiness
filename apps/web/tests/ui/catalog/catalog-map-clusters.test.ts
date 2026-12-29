/** The places of the taste map drawn together: which are one area, and what is said of it. */
import fc from 'fast-check';
import { describe, expect, it } from 'vitest';

import {
  clusterPlaces,
  regionTallies,
  type PlacedEntry,
} from '$lib/features/catalog/catalog-map-clusters.ts';
import type { CatalogEntry } from '$lib/state/catalog-types.ts';

import { entry } from './catalog-fixtures.ts';

const at = (id: string, lat: number, lng: number, change: Partial<CatalogEntry> = {}) =>
  entry(id, { ...change, lat, lng }) as PlacedEntry;
const members = (places: readonly PlacedEntry[]) =>
  clusterPlaces(places).map(({ entries }) => entries.map(({ id }) => id).sort());
const middles = (places: readonly PlacedEntry[]) =>
  clusterPlaces(places).map(({ id, lat, lng }) => ({ id, lat, lng }));

describe('the areas of the taste map', () => {
  it('say how many places they have, their mean, their best and their region', () => {
    const seoul = [
      at('a', 37.5, 127, { title: 'Plain', ratingHalf: 6, region: 'Mapo' }),
      at('b', 37.52, 127.02, { title: 'Best', ratingHalf: 9, region: 'Seongsu' }),
      at('c', 37.54, 127.01, { title: 'Unrated', region: 'Seongsu' }),
    ];
    const [first, second, ...rest] = clusterPlaces([at('z', 48.85, 2.35), ...seoul]);
    expect(first).toMatchObject({
      id: 'area:a',
      lat: 37.52,
      lng: 127.01,
      count: 3,
      averageRatingHalf: 7.5,
      topTitle: 'Best',
      regionLabel: 'Seongsu',
    });
    expect(first?.entries.map(({ id }) => id)).toEqual(['b', 'a', 'c']);
    expect(second).toMatchObject({ count: 1, averageRatingHalf: null, regionLabel: '' });
    expect(rest).toEqual([]);
  });

  it('are as fine as the places are spread, and not parted by a line of the grid', () => {
    // Two streets of one quarter, told apart; with another continent there, one area.
    const quarter = [at('a', 37.5, 127), at('b', 37.5, 127.001), at('c', 37.52, 127.02)];
    expect(members(quarter)).toEqual([['a', 'b'], ['c']]);
    expect(members([...quarter, at('ny', 40.7, -74)])).toEqual([['a', 'b', 'c'], ['ny']]);
    expect(members([at('a', 1, 1), at('b', 1, 1)])).toEqual([['a', 'b']]);
    // Either side of 180°, and of 0°, where lines of every grid are.
    expect(members([at('e', -17, 179.99), at('w', -17, -179.99), at('s', -45, 170)])).toEqual([
      ['e', 'w'],
      ['s'],
    ]);
    expect(members([at('e', 51.5, 0.01), at('w', 51.5, -0.01), at('p', 48.8, 9)])).toEqual([
      ['e', 'w'],
      ['p'],
    ]);
    expect(clusterPlaces([])).toEqual([]);
  });

  it('are the same where adding up the other way around gives another sum', () => {
    const lats = [0.00299, 0.00302, 0.0029915000000000002, 0.0045005];
    const places = lats.map((lat, n) => at('abcd'.charAt(n), lat, 1));
    expect(middles([...places].reverse())).toEqual(middles(places));
  });

  it('hold every place once, and are the same in whatever order the places come', () => {
    const degrees = (most: number) => fc.integer({ min: -most * 100, max: most * 100 });
    const places = fc
      .array(fc.tuple(degrees(90), degrees(180)), { maxLength: 40 })
      .map((points) => points.map(([lat, lng], n) => at(`p${String(n)}`, lat / 100, lng / 100)));
    fc.assert(
      fc.property(places, (all) => {
        const clusters = clusterPlaces(all);
        expect(clusters.flatMap(({ entries }) => entries.map(({ id }) => id)).sort()).toEqual(
          all.map(({ id }) => id).sort(),
        );
        expect(new Set(clusters.map(({ id }) => id)).size).toBe(clusters.length);
        expect(members([...all].reverse())).toEqual(members(all));
        expect(middles([...all].reverse())).toEqual(middles(all));
      }),
    );
  });
});

it('counts the places of each region, the most first and then by name', () => {
  const places = [' Shibuya', 'Mapo', '', 'Shibuya', 'Gangnam'].map((region, n) =>
    at(String(n), 1, 1, { region }),
  );
  expect(regionTallies(places)).toEqual([
    { name: 'Shibuya', count: 2 },
    { name: 'Gangnam', count: 1 },
    { name: 'Mapo', count: 1 },
  ]);
});
