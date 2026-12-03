/**
 * The address of a trip (`/w/<workspace>/trips/<trip>?tab=…`), for
 * `route-path.ts`: the plan of its days without `tab`, else one of its other
 * tabs; a `tab` it does not have is the plan.
 */
import { buildUrl } from '$lib/logic/urls.ts';

/** A trip's tabs past its first (the plan of the days). */
export type TripTab = 'bookings' | 'expenses' | 'prep';

export interface TripRoute {
  readonly kind: 'trip';
  readonly workspaceId: string;
  readonly tripId: string;
  readonly tripTab?: TripTab;
}

/** The route of a trip at a tab, read from an address or asked for. */
export function tripRoute(
  workspaceId: string,
  tripId: string,
  tab: string | null | undefined,
): TripRoute {
  const tripTab = tab === 'bookings' || tab === 'expenses' || tab === 'prep' ? tab : undefined;
  return { kind: 'trip', workspaceId, tripId, ...(tripTab ? { tripTab } : {}) };
}

export function tripPath(route: TripRoute, basePath: string): string {
  const path = `/w/${encodeURIComponent(route.workspaceId)}/trips/${encodeURIComponent(route.tripId)}`;
  return buildUrl(path, basePath) + (route.tripTab ? `?tab=${route.tripTab}` : '');
}
