/**
 * A trip's store over the memory backend, as over the server: an own-space
 * trip keeps its places (no map service until its owner opts in), changes
 * show at once and are read back, a refused change is told and undone, a
 * change elsewhere is read again, and a read that a change (or the trip's
 * deletion) overtook is dropped rather than shown. Every name and place is made up.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { isBackendError, type Backend } from '$lib/state/index.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { ownSpaceOf } from '$lib/state/memory/spaces.ts';
import { createTrip, TripStore } from '$lib/state/trip.svelte.ts';
import type { TripSnapshot, Trips } from '$lib/state/trip-types.ts';

function makeEnv() {
  const { world, readerId } = seedWorld([]);
  const backend = new MemoryBackend(world, readerId);
  return {
    world,
    readerId,
    backend,
    shared: world.workspace.id,
    own: ownSpaceOf(world, readerId).id,
  };
}

const stores: TripStore[] = [];
afterEach(() => {
  for (const store of stores.splice(0)) store.close();
  vi.useRealTimers();
});

async function openStore(
  backend: Backend,
  workspaceId: string,
  tripId: string,
): Promise<TripStore> {
  const store = new TripStore(backend, workspaceId, tripId);
  stores.push(store);
  store.open();
  await vi.waitFor(() => {
    expect(store.status).toBe('ready');
  });
  return store;
}

describe('a trip in memory', () => {
  it('keeps an own-space trip to itself and lets a shared one use the map service', async () => {
    const { world, backend, shared, own } = makeEnv();
    world.tripGeo = { enabled: true, hasKey: true, keyHint: '…abcd', updatedAt: 1 };
    const mine = await createTrip(backend, own, { title: 'Solo trip', visibility: 'open' });
    const ours = await createTrip(backend, shared, { title: 'Team trip', visibility: 'open' });
    expect(mine.visibility).toBe('private');
    const trips = await backend.trips();
    const personal = await trips.snapshot(own, mine.id);
    expect(personal.settings.allowExternalGeo).toBe(false);
    expect(personal.geoStatus.externalGeoAllowed).toBe(false);
    const refusal = await trips.searchPlaces(own, mine.id, 'cafe').catch((error: unknown) => error);
    expect(isBackendError(refusal) && refusal.reason).toBe('external_geo_disabled');
    const estimate = await trips.computeRoute(
      own,
      mine.id,
      { lat: 37.5, lng: 127 },
      { lat: 37.6, lng: 127.1 },
      'drive',
    );
    expect(estimate.source).toBe('haversine_estimate');
    expect((await trips.snapshot(shared, ours.id)).geoStatus.externalGeoAllowed).toBe(true);

    await trips.putSettings(own, mine.id, { allowExternalGeo: true });
    expect((await trips.snapshot(own, mine.id)).geoStatus.externalGeoAllowed).toBe(true);
  });

  it('shows a change at once, reads it back, and ripples a day', async () => {
    const { backend, shared } = makeEnv();
    const trip = await createTrip(backend, shared, { title: 'Coast', visibility: 'open' });
    const store = await openStore(backend, shared, trip.id);
    const first = await store.add('stops', {
      title: 'Lookout',
      dayDate: '2031-05-01',
      arriveTime: '09:00',
      departTime: '10:05',
    });
    const second = await store.add('stops', {
      title: 'Harbor',
      dayDate: '2031-05-01',
      arriveTime: '10:20',
      transitMinutes: 35,
    });
    await vi.waitFor(() => {
      expect(
        store.snapshot?.stops.find((one) => one.id === second.id)?.transitConflictMinutes,
      ).toBe(20);
    });

    const patching = store.patch('stops', first.id, { title: 'Sunrise lookout' });
    expect(store.snapshot?.stops.find((one) => one.id === first.id)?.title).toBe('Sunrise lookout');
    await patching;

    await store.shiftDay('2031-05-01', second.id, 30);
    await vi.waitFor(() => {
      const moved = store.snapshot?.stops.find((one) => one.id === second.id);
      expect(moved?.arriveTime).toBe('10:50');
      expect(moved?.transitConflictMinutes).toBeNull();
    });
    expect(store.snapshot?.days.map((day) => day.dayDate)).toEqual(['2031-05-01']);
  });

  it('tells a refused change and shows what is saved again', async () => {
    const { backend, shared } = makeEnv();
    const trip = await createTrip(backend, shared, { title: 'Hills', visibility: 'open' });
    const store = await openStore(backend, shared, trip.id);
    const stop = await store.add('stops', { title: 'Pass', dayDate: '2031-07-01' });
    const refused = await store
      .patch('stops', stop.id, { dayDate: 'someday' })
      .catch((error: unknown) => error);
    expect(isBackendError(refused) && refused.status).toBe(400);
    expect(store.problem).toBe(refused);
    await vi.waitFor(() => {
      expect(store.snapshot?.stops.find((one) => one.id === stop.id)?.dayDate).toBe('2031-07-01');
    });
  });

  it('reads again when the trip changes elsewhere', async () => {
    const { world, readerId, backend, shared } = makeEnv();
    const trip = await createTrip(backend, shared, { title: 'Islands', visibility: 'open' });
    const store = await openStore(backend, shared, trip.id);
    const elsewhere = await new MemoryBackend(world, readerId).trips();
    await elsewhere.add(shared, trip.id, 'packing', { title: 'Sunscreen', scope: 'shared' });
    await vi.waitFor(() => {
      expect(store.snapshot?.packingItems.map((item) => item.title)).toEqual(['Sunscreen']);
    });
  });

  it('keeps a deleted trip gone when a read from before it arrives', async () => {
    let answer: ((snapshot: TripSnapshot) => void) | undefined;
    let tell: ((change: { kind: string; containerId?: string }) => void) | undefined;
    const { backend, shared } = makeEnv();
    const real = await backend.trips();
    const trip = await createTrip(backend, shared, { title: 'Delta', visibility: 'open' });
    const before = await real.snapshot(shared, trip.id);
    // The first read waits to be answered by hand, after the deletion is heard.
    const slow = {
      snapshot: () => new Promise<TripSnapshot>((resolve) => (answer = resolve)),
    } as unknown as Trips;
    const store = new TripStore(
      {
        trips: () => Promise.resolve(slow),
        watchContainer: (_id: string, listen: NonNullable<typeof tell>) => {
          tell = listen;
          return () => undefined;
        },
        myPermissions: () => new Promise(() => undefined),
      } as unknown as Backend,
      shared,
      trip.id,
    );
    stores.push(store);
    store.open();
    await vi.waitFor(() => {
      expect(answer).toBeDefined();
    });
    tell?.({ kind: 'containerDeleted', containerId: trip.id });
    answer?.(before);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(store.status).toBe('missing');
    expect(store.snapshot).toBeUndefined();
  });

  it('drops a read that a change overtook', async () => {
    let answer: ((snapshot: TripSnapshot) => void) | undefined;
    const { backend, shared } = makeEnv();
    const real = await backend.trips();
    const trip = await createTrip(backend, shared, { title: 'Valley', visibility: 'open' });
    const before = await real.snapshot(shared, trip.id);
    // Only what the store calls: the first read waits until it is answered by hand.
    const slow = {
      snapshot: (...args: Parameters<Trips['snapshot']>) =>
        answer
          ? real.snapshot(...args)
          : new Promise<TripSnapshot>((resolve) => (answer = resolve)),
      putSettings: (...args: Parameters<Trips['putSettings']>) => real.putSettings(...args),
    } as unknown as Trips;
    const store = new TripStore(
      {
        trips: () => Promise.resolve(slow),
        watchContainer: () => () => undefined,
        myPermissions: (id: string) => backend.myPermissions(id),
      } as unknown as Backend,
      shared,
      trip.id,
    );
    stores.push(store);
    const reading = store.load();
    await vi.waitFor(() => {
      expect(answer).toBeDefined();
    });
    const stale = { ...before, settings: { ...before.settings, homeCurrency: 'KRW' } };
    store.snapshot = before;
    const writing = store.putSettings({ homeCurrency: 'JPY' });
    answer?.(stale);
    await reading;
    expect(store.snapshot.settings.homeCurrency).toBe('JPY');
    await writing;
    await vi.waitFor(() => {
      expect(store.snapshot?.settings.homeCurrency).toBe('JPY');
    });
  });
});
