/**
 * The places of the taste map drawn together into areas, for a catalog of more places than
 * can be told apart as pins. The places are put on a grid as fine as they are spread (the map
 * fits all of them, so a cell is about as wide on the screen whether they fill a city or the
 * world), and a cell is joined with those beside it whose places are near its own: a line of
 * the grid through a neighbourhood does not part it. The same places give the same areas, in
 * whatever order they come. Cells are held against those beside them, never place against place.
 */
import type { CatalogEntry, CatalogTally } from '$lib/state/catalog-types.ts';

import { talliesOf } from './catalog.ts';

export type PlacedEntry = CatalogEntry & { lat: number; lng: number };

/** Places near each other, as one pin says them. */
export interface PlaceCluster {
  /** The same for the same places; never the id of an entry. */
  id: string;
  /** The middle of its places. */
  lat: number;
  lng: number;
  /** The best rated first, equals as they came. */
  entries: PlacedEntry[];
  count: number;
  /** The mean of those rated, in half stars; null where none is. */
  averageRatingHalf: number | null;
  topTitle: string;
  /** The region most of its places name; empty where none names one. */
  regionLabel: string;
}

/** From how many places on the map they may be shown as areas. */
export const CLUSTERS_FROM = 4;

/** How many cells the places are spread over, the longer way. */
const CELLS_ACROSS = 8;
/** The least a cell is, in degrees: some 200 metres, a few blocks. */
const LEAST_CELL = 0.002;
/** How near the middles of two cells side by side are, in cells, for their places to be one area. */
const NEAR = 0.75;

interface Point {
  lat: number;
  lng: number;
}

interface Cell extends Point {
  row: number;
  column: number;
  places: PlacedEntry[];
}

/** A longitude from -180 up to 180, however many times around the world it was written. */
const wrapped = (lng: number): number => ((((lng + 180) % 360) + 360) % 360) - 180;

function spanOf(values: readonly number[]): number {
  let [least, most] = [Infinity, -Infinity];
  for (const value of values) [least, most] = [Math.min(least, value), Math.max(most, value)];
  return most - least;
}

/** How wide a cell is, in degrees; a whole number of them goes around the world. */
function cellOf(places: readonly PlacedEntry[]): number {
  const lngs = places.map(({ lng }) => wrapped(lng));
  // Fiji lies on both sides of 180°: measured from there, it is no wider than it is.
  const across = Math.min(spanOf(lngs), spanOf(lngs.map((lng) => (lng < 0 ? lng + 360 : lng))));
  const tall = spanOf(places.map(({ lat }) => lat));
  return 360 / Math.floor(360 / Math.max(LEAST_CELL, across / CELLS_ACROSS, tall / CELLS_ACROSS));
}

/** The middle of `places`, to some ten centimetres; added up by id, as another order may round apart. */
function middleOf(places: readonly PlacedEntry[]): Point {
  const ordered = [...places].sort((a, b) => (a.id < b.id ? -1 : 1));
  const from = ordered[0]?.lng ?? 0;
  let [lat, lng] = [0, 0];
  for (const place of ordered) {
    lat += place.lat;
    lng += wrapped(place.lng - from);
  }
  const rounded = (degrees: number): number => Number(degrees.toFixed(6));
  return { lat: rounded(lat / places.length), lng: rounded(wrapped(from + lng / places.length)) };
}

function cellsOf(places: readonly PlacedEntry[], cell: number): Map<string, Cell> {
  const cells = new Map<string, Cell>();
  for (const place of places) {
    const row = Math.floor((place.lat + 90) / cell);
    const column = Math.floor((wrapped(place.lng) + 180) / cell);
    const key = `${row}:${column}`;
    const found = cells.get(key);
    if (found) found.places.push(place);
    else cells.set(key, { row, column, places: [place], lat: 0, lng: 0 });
  }
  for (const found of cells.values()) Object.assign(found, middleOf(found.places));
  return cells;
}

function clusterOf(entries: PlacedEntry[]): PlaceCluster {
  const rated = entries.flatMap(({ ratingHalf }) => (ratingHalf === null ? [] : [ratingHalf]));
  const first = entries.reduce((least, { id }) => (id < least ? id : least), entries[0]?.id ?? '');
  return {
    id: `area:${first}`,
    ...middleOf(entries),
    entries,
    count: entries.length,
    averageRatingHalf:
      rated.length === 0 ? null : rated.reduce((sum, half) => sum + half, 0) / rated.length,
    topTitle: entries[0]?.title ?? '',
    regionLabel: regionTallies(entries)[0]?.name ?? '',
  };
}

/** `places` as areas, the one of the most places first; one far from the others is one of its own. */
export function clusterPlaces(places: readonly PlacedEntry[]): PlaceCluster[] {
  if (places.length === 0) return [];
  const cell = cellOf(places);
  const columns = Math.round(360 / cell);
  const cells = cellsOf(places, cell);
  const order = new Map(places.map(({ id }, at) => [id, at]));
  const isNear = (one: Point, other: Point): boolean =>
    Math.hypot(one.lat - other.lat, wrapped(one.lng - other.lng)) <= cell * NEAR;

  // The fullest cell takes in its neighbours first, whatever order the places came in.
  const fullest = [...cells.values()].sort(
    (a, b) => b.places.length - a.places.length || a.row - b.row || a.column - b.column,
  );
  const joined = new Set<Cell>();
  const clusters: PlaceCluster[] = [];
  for (const middle of fullest) {
    if (joined.has(middle)) continue;
    let held: PlacedEntry[] = [];
    for (const down of [0, -1, 1]) {
      for (const right of [0, -1, 1]) {
        const column = (middle.column + right + columns) % columns;
        const beside = cells.get(`${middle.row + down}:${column}`);
        if (!beside || joined.has(beside) || !isNear(middle, beside)) continue;
        joined.add(beside);
        held = held.concat(beside.places);
      }
    }
    held.sort(
      (a, b) =>
        (b.ratingHalf ?? 0) - (a.ratingHalf ?? 0) ||
        (order.get(a.id) ?? 0) - (order.get(b.id) ?? 0),
    );
    clusters.push(clusterOf(held));
  }
  return clusters.sort((a, b) => b.count - a.count || (a.id < b.id ? -1 : 1));
}

/** How many of `places` are in each region named, the most first. */
export function regionTallies(places: readonly PlacedEntry[]): CatalogTally[] {
  return talliesOf(places.map(({ region }) => region));
}
