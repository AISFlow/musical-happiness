/**
 * Pure conversion from trip stops, lodgings, Plan B marks, and decoded route legs
 * into `VectorMap` pins and GeoJSON-ready route polylines.
 */
import type { VectorMapPin, VectorMapRoute } from '$lib/components/vector-map/types.ts';
import { circled } from '$lib/logic/trip-timeline.ts';
import type { GeoPoint, TripStop } from '$lib/state/trip-types.ts';

import type { MapMark } from './trip-format.ts';

export interface TripLegData {
  id: string;
  line: readonly GeoPoint[];
  stop: TripStop & GeoPoint;
}

const DASHED_MODES = new Set(['walk', 'flight', 'ferry']);

export function tripVectorPins(
  placed: readonly (TripStop & GeoPoint)[],
  numbers: ReadonlyMap<string, number>,
  lodgings: readonly MapMark[],
  planB: readonly MapMark[],
  selected: string | undefined,
): VectorMapPin[] {
  const pins: VectorMapPin[] = [];
  for (const mark of planB) {
    pins.push({
      id: `planb:${mark.id}`,
      lat: mark.lat,
      lng: mark.lng,
      label: mark.title,
      badge: '★',
      kind: 'planb',
    });
  }
  for (const mark of lodgings) {
    pins.push({
      id: `lodging:${mark.id}`,
      lat: mark.lat,
      lng: mark.lng,
      label: mark.title,
      badge: '🏨',
      kind: 'lodging',
    });
  }
  for (const stop of placed) {
    const num = numbers.get(stop.id);
    pins.push({
      id: stop.id,
      lat: stop.lat,
      lng: stop.lng,
      label: `${circled(num ?? 0)} ${stop.title}`,
      badge: num === undefined ? '' : String(num),
      kind: 'stop',
      selected: selected === stop.id,
    });
  }
  return pins;
}

export function tripVectorRoutes(legs: readonly TripLegData[]): VectorMapRoute[] {
  return legs.map((leg) => ({
    id: leg.id,
    points: leg.line,
    dashed: DASHED_MODES.has(leg.stop.transitMode),
    label: leg.stop.title,
  }));
}
