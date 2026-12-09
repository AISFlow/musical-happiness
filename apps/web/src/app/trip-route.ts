/**
 * The address of a trip (`/w/<workspace>/trips/<trip>?note=…&tab=…`), for
 * `route-path.ts`: the note shown (`note`, else the trip's own choice) and, on
 * a phone, the pane (`tab`: the notes without it, else the map or the money);
 * a `tab` it does not have is the notes.
 */
import { buildUrl } from '$lib/logic/urls.ts';

/** A trip's panes past its first (the notes), as a phone shows one at a time. */
export type TripTab = 'map' | 'money';

export interface TripRoute {
  readonly kind: 'trip';
  readonly workspaceId: string;
  readonly tripId: string;
  readonly tripTab?: TripTab;
  readonly tripNote?: string;
}

/** The route of a trip at a note and a pane, read from an address or asked for. */
export function tripRoute(
  workspaceId: string,
  tripId: string,
  tab: string | null | undefined,
  note?: string | null,
): TripRoute {
  const tripTab = tab === 'map' || tab === 'money' ? tab : undefined;
  return {
    kind: 'trip',
    workspaceId,
    tripId,
    ...(tripTab ? { tripTab } : {}),
    ...(note ? { tripNote: note } : {}),
  };
}

/** What `/w/{ws}/trips/…` stands for: a trip at its note and pane, or nothing with more or less. */
export function tripAddress(
  workspaceId: string,
  tripId: string | undefined,
  more: string | undefined,
  search: string,
): TripRoute | { kind: 'unknown' } {
  if (tripId === undefined || more !== undefined) return { kind: 'unknown' };
  const query = new URLSearchParams(search);
  return tripRoute(workspaceId, tripId, query.get('tab'), query.get('note'));
}

export function tripPath(route: TripRoute, basePath: string): string {
  const path = `/w/${encodeURIComponent(route.workspaceId)}/trips/${encodeURIComponent(route.tripId)}`;
  const query = new URLSearchParams();
  if (route.tripNote) query.set('note', route.tripNote);
  if (route.tripTab) query.set('tab', route.tripTab);
  const search = query.toString();
  return buildUrl(path, basePath) + (search ? `?${search}` : '');
}
