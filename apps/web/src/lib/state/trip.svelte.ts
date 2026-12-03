/**
 * One trip on the screen: its snapshot (the four tabs at once), what the reader
 * may do with it, and every change, each followed by a fresh read so that the
 * computed parts (days, conflicts, settlement) stay the server's.
 *
 * Order: a read is shown only if no write began or ended while it was on the
 * way (`#generation`); one overtaken is read again once the writes settle.
 * Changes heard from others (`tripChanged`, a resync) and the echo of the
 * reader's own come together into one read (`#soon`).
 */
import type { Container } from '../logic/wire.ts';

import type { ContainerPermissions } from './authority-types.ts';
import type { Backend } from './backend.ts';
import { BackendError, isBackendError } from './problems.ts';
import type {
  TripDraft,
  TripListName,
  TripLists,
  TripSettings,
  TripSettingsUpdate,
  TripSnapshot,
  Trips,
  TripStopDemoteRequest,
  TripWishlistPromoteRequest,
} from './trip-types.ts';

export type TripStatus = 'loading' | 'ready' | 'missing' | 'failed';

/** Loads the trips' calls of `backend`, or refuses where it has none. */
export async function tripsOf(backend: Backend): Promise<Trips> {
  if (!backend.trips) throw new BackendError(404, { detail: 'no trips here' });
  return backend.trips();
}

/** Makes a trip in the workspace; the caller shows it in the sidebar and opens it. */
export async function createTrip(
  backend: Backend,
  workspaceId: string,
  draft: TripDraft,
): Promise<Container> {
  return (await tripsOf(backend)).createTrip(workspaceId, draft);
}

export class TripStore {
  readonly workspaceId: string;
  readonly tripId: string;
  readonly #backend: Backend;
  snapshot = $state.raw<TripSnapshot | undefined>(undefined);
  status = $state<TripStatus>('loading');
  permissions = $state.raw<ContainerPermissions | undefined>(undefined);
  /** The last refusal of a change, for the screen to say; cleared by the next change. */
  problem = $state.raw<unknown>(undefined);
  /** Writes on the way. */
  pending = $state(0);
  readonly canEdit = $derived(this.permissions?.canEdit ?? false);
  readonly canShare = $derived(this.permissions?.canShare ?? false);

  #trips: Promise<Trips> | undefined;
  #generation = 0;
  #reading: AbortController | undefined;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #stop: (() => void) | undefined;
  #closed = false;
  /** Deleted, as heard: no later read shows it again. */
  #gone = false;

  constructor(backend: Backend, workspaceId: string, tripId: string) {
    this.#backend = backend;
    this.workspaceId = workspaceId;
    this.tripId = tripId;
  }

  #api(): Promise<Trips> {
    return (this.#trips ??= tripsOf(this.#backend));
  }

  /** Starts: the first read, the permissions, and listening to changes. */
  open(): void {
    this.#stop = this.#backend.watchContainer(this.tripId, (change) => {
      if (change.kind === 'trip' || change.kind === 'resync' || change.kind === 'container') {
        this.#soon();
      } else if (change.kind === 'containerDeleted' && change.containerId === this.tripId) {
        // Gone: a read already on its way is not to bring it back.
        this.#gone = true;
        this.#generation += 1;
        this.#reading?.abort();
        clearTimeout(this.#timer);
        this.status = 'missing';
      }
    });
    void this.load();
    void this.#backend.myPermissions(this.tripId).then(
      (permissions) => {
        if (!this.#closed) this.permissions = permissions;
      },
      () => undefined,
    );
  }

  close(): void {
    this.#closed = true;
    this.#stop?.();
    this.#reading?.abort();
    clearTimeout(this.#timer);
  }

  get closed(): boolean {
    return this.#closed;
  }

  #soon(): void {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      if (this.pending === 0) void this.load();
    }, 120);
  }

  /** Reads the trip; a read overtaken by a write is dropped and asked again. */
  async load(): Promise<void> {
    if (this.#closed || this.#gone) return;
    this.#reading?.abort();
    const reading = new AbortController();
    this.#reading = reading;
    const generation = this.#generation;
    try {
      const api = await this.#api();
      const read = await api.snapshot(this.workspaceId, this.tripId, reading.signal);
      // Closing gives the reading up, too.
      if (reading.signal.aborted) return;
      if (generation !== this.#generation) {
        if (this.pending === 0) this.#soon();
        return;
      }
      this.snapshot = read;
      this.status = 'ready';
    } catch (error) {
      if (reading.signal.aborted) return;
      if (isBackendError(error) && (error.status === 404 || error.status === 403)) {
        this.status = 'missing';
      } else if (!this.snapshot) {
        this.status = 'failed';
      }
    }
  }

  /** Runs a write, then reads the trip again; a refusal is kept in `problem` and thrown. */
  async #write<T>(
    run: (api: Trips) => Promise<T>,
    local?: (snapshot: TripSnapshot) => TripSnapshot,
  ): Promise<T> {
    this.#generation += 1;
    this.pending += 1;
    this.problem = undefined;
    if (local && this.snapshot) this.snapshot = local(this.snapshot);
    try {
      return await run(await this.#api());
    } catch (error) {
      this.problem = error;
      throw error;
    } finally {
      this.#generation += 1;
      this.pending -= 1;
      if (this.pending === 0) void this.load();
    }
  }

  add<L extends TripListName>(list: L, draft: TripLists[L]['draft']): Promise<TripLists[L]['row']> {
    return this.#write((api) => api.add(this.workspaceId, this.tripId, list, draft));
  }

  patch<L extends TripListName>(
    list: L,
    id: string,
    patch: TripLists[L]['patch'],
  ): Promise<TripLists[L]['row']> {
    return this.#write(
      (api) => api.patch(this.workspaceId, this.tripId, list, id, patch),
      (snapshot) => withRow(snapshot, list, id, (row) => ({ ...row, ...defined(patch) })),
    );
  }

  remove(list: TripListName, id: string): Promise<void> {
    return this.#write(
      (api) => api.remove(this.workspaceId, this.tripId, list, id),
      (snapshot) => withRow(snapshot, list, id, () => undefined),
    );
  }

  putSettings(update: TripSettingsUpdate) {
    return this.#write(
      (api) => api.putSettings(this.workspaceId, this.tripId, update),
      (snapshot) => ({ ...snapshot, settings: settingsAfter(snapshot.settings, update) }),
    );
  }

  shiftDay(dayDate: string, fromStopId: string, delta: number) {
    return this.#write((api) =>
      api.shiftDay(this.workspaceId, this.tripId, dayDate, fromStopId, delta),
    );
  }

  promote(itemId: string, ask: TripWishlistPromoteRequest) {
    return this.#write((api) => api.promote(this.workspaceId, this.tripId, itemId, ask));
  }

  demote(stopId: string, ask: TripStopDemoteRequest) {
    return this.#write((api) => api.demote(this.workspaceId, this.tripId, stopId, ask));
  }

  /** The trips' calls, for what reads without changing (geo, exports). */
  api(): Promise<Trips> {
    return this.#api();
  }
}

/** The settings once `update` is saved: what it names, a `null` date cleared and other `null`s kept. */
function settingsAfter(settings: TripSettings, update: TripSettingsUpdate): TripSettings {
  const next: Record<string, unknown> = { ...settings };
  for (const [key, value] of Object.entries(update)) {
    if (value === undefined || (value === null && key !== 'startDate' && key !== 'endDate'))
      continue;
    next[key] = value;
  }
  return next as unknown as TripSettings;
}

/** The fields of a patch that it sets (absent ones and `null`s of fields kept are left out). */
function defined<T extends object>(patch: T): Partial<T> {
  return Object.fromEntries(Object.entries(patch).filter(([, v]) => v !== undefined)) as Partial<T>;
}

const SNAPSHOT_LISTS = {
  stops: 'stops',
  bookings: 'bookings',
  travelers: 'travelers',
  expenses: 'expenses',
  packing: 'packingItems',
  tasks: 'tasks',
  contacts: 'contacts',
  wishlist: 'wishlist',
} as const satisfies Record<TripListName, keyof TripSnapshot>;

/** The snapshot with the row `id` of `list` changed (or gone, for `undefined`). */
function withRow<L extends TripListName>(
  snapshot: TripSnapshot,
  list: L,
  id: string,
  change: (row: TripLists[L]['row']) => TripLists[L]['row'] | undefined,
): TripSnapshot {
  const key = SNAPSHOT_LISTS[list];
  const rows = snapshot[key] as TripLists[L]['row'][];
  const next = rows.flatMap((row) => (row.id === id ? (change(row) ?? []) : [row]));
  return { ...snapshot, [key]: next };
}
