/**
 * A trip's store over the memory backend, as over the server: an own-space
 * trip keeps its places (no map service until its owner opts in), a trip is
 * made with its notes (an overview, a note a day of its dates, the Plan B),
 * changes show at once and are read back, the places a note names are on the
 * trip with the way of its day, a refused change is told and undone, a change
 * elsewhere (a note written in its room among them) is read again, and a read
 * that a change (or the trip's deletion)
 * overtook is dropped rather than shown. A refused change leaves the screen
 * even when the read after it fails; rates are saved one after another; who
 * may edit is asked again when the trip's sharing changes. A trip's copy takes
 * its notes, and its files are well formed. Every name and place is made up.
 */

/** A backend over `trips`, telling its changes to `tell`, with `permissions` asked by turns. */
function stubBackend(
  trips: Trips,
  permissions: (id: string) => Promise<unknown> = () => new Promise(() => undefined),
  tell?: (listen: (change: { kind: string }) => void) => void,
): Backend {
  return {
    trips: () => Promise.resolve(trips),
    watchContainer: (_id: string, listen: (change: { kind: string }) => void) => {
      tell?.(listen);
      return () => undefined;
    },
    members: () => Promise.resolve([]),
    myPermissions: permissions,
  } as unknown as Backend;
}
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';

import { isBackendError, type Backend } from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { FIELD, roomsOf } from '$lib/state/memory/rooms.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { ownSpaceOf } from '$lib/state/memory/spaces.ts';
import { exportText } from '$lib/state/memory/trip-exports.ts';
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

  it('refuses a new home currency of a trip with a budget that leaves the budget out, as the server does', async () => {
    const { backend, shared } = makeEnv();
    const trips = await backend.trips();
    const trip = await createTrip(backend, shared, { title: 'Budgeted', visibility: 'open' });
    await trips.putSettings(shared, trip.id, { budgetHomeMinor: 100 });
    const refusal = await trips
      .putSettings(shared, trip.id, { homeCurrency: 'JPY' })
      .catch((error: unknown) => error);
    expect(isBackendError(refusal) && refusal.status).toBe(400);
    expect(isBackendError(refusal) && refusal.errors[0]?.pointer).toBe('/budgetHomeMinor');
    expect((await trips.snapshot(shared, trip.id)).settings).toMatchObject({
      homeCurrency: 'KRW',
      budgetHomeMinor: 100,
    });
    const moved = await trips.putSettings(shared, trip.id, {
      homeCurrency: 'JPY',
      budgetHomeMinor: 100,
    });
    expect(moved).toMatchObject({ homeCurrency: 'JPY', budgetHomeMinor: 100 });
    // The same currency again, and a trip without a budget, need no word of it.
    await trips.putSettings(shared, trip.id, { homeCurrency: 'JPY' });
    await trips.putSettings(shared, trip.id, { budgetHomeMinor: null });
    await trips.putSettings(shared, trip.id, { homeCurrency: 'USD' });
  });

  it('makes a trip with a note a day of its dates, between its overview and its Plan B', async () => {
    const { backend, shared } = makeEnv();
    const trip = await createTrip(backend, shared, {
      title: 'Coast',
      visibility: 'open',
      startDate: '2031-05-01',
      endDate: '2031-05-03',
    });
    const store = await openStore(backend, shared, trip.id);
    expect(store.snapshot?.notes.map((note) => [note.sectionKind, note.dayDate ?? null])).toEqual([
      ['overview', null],
      ['day', '2031-05-01'],
      ['day', '2031-05-02'],
      ['day', '2031-05-03'],
      ['plan_b', null],
    ]);
    const undated = await createTrip(backend, shared, { title: 'Someday', visibility: 'open' });
    const read = await (await backend.trips()).snapshot(shared, undated.id);
    expect(read.notes.map((note) => note.sectionKind)).toEqual(['overview', 'day', 'plan_b']);
  });

  it('shows a change at once, reads it back, and puts the places of a note on the trip', async () => {
    const { backend, shared } = makeEnv();
    const trip = await createTrip(backend, shared, { title: 'Coast', visibility: 'open' });
    const store = await openStore(backend, shared, trip.id);
    const day = store.snapshot?.notes.find((note) => note.sectionKind === 'day');
    if (!day) throw new Error('no day note');

    const renaming = store.patchNote(day.id, { title: 'Harbor day' });
    expect(store.snapshot?.notes.find((note) => note.id === day.id)?.title).toBe('Harbor day');
    await renaming;

    const read = await (await backend.trips()).note(shared, trip.id, day.id);
    await store.patchNote(day.id, {
      dayDate: '2031-05-01',
      readAt: read.updatedAt,
      body: {
        type: 'doc',
        content: [
          {
            type: 'paragraph',
            content: [{ type: 'text', text: '09:00 Harbor 37.5000, 127.0000' }],
          },
          { type: 'paragraph', content: [{ type: 'text', text: 'Lookout 37.5050, 127.0050' }] },
        ],
      },
    });
    await vi.waitFor(() => {
      expect(store.snapshot?.extractedPlaces.map((place) => [place.label, place.time])).toEqual([
        ['Harbor', '09:00'],
        ['Lookout', undefined],
      ]);
    });
    const summary = store.snapshot?.daySummaries.find((one) => one.noteId === day.id);
    expect(summary?.dayDate).toBe('2031-05-01');
    expect(summary?.legs.map((leg) => leg.mode)).toEqual(['walk']);

    const added = await store.addNote({ title: 'Day 2', sectionKind: 'day', after: day.id });
    await vi.waitFor(() => {
      const ids = store.snapshot?.notes.map((note) => note.id) ?? [];
      expect(ids.indexOf(added.id)).toBe(ids.indexOf(day.id) + 1);
    });
    const removing = store.removeNote(added.id);
    expect(store.snapshot?.notes.some((note) => note.id === added.id)).toBe(false);
    await removing;
  });

  it('tells a refused change and shows what is saved again', async () => {
    const { backend, shared } = makeEnv();
    const trip = await createTrip(backend, shared, { title: 'Hills', visibility: 'open' });
    const store = await openStore(backend, shared, trip.id);
    const day = store.snapshot?.notes.find((note) => note.sectionKind === 'day');
    if (!day) throw new Error('no day note');
    await store.patchNote(day.id, { dayDate: '2031-07-01' });
    const refused = await store
      .patchNote(day.id, { dayDate: 'someday' })
      .catch((error: unknown) => error);
    expect(isBackendError(refused) && refused.status).toBe(400);
    expect(store.problem).toBe(refused);
    await vi.waitFor(() => {
      expect(store.snapshot?.notes.find((note) => note.id === day.id)?.dayDate).toBe('2031-07-01');
    });
  });

  it('reads again when the trip changes elsewhere', async () => {
    const { world, readerId, backend, shared } = makeEnv();
    const trip = await createTrip(backend, shared, { title: 'Islands', visibility: 'open' });
    const store = await openStore(backend, shared, trip.id);
    const elsewhere = await new MemoryBackend(world, readerId).trips();
    await elsewhere.add(shared, trip.id, 'travelers', { name: 'Robin' });
    await vi.waitFor(() => {
      expect(store.snapshot?.travelers.map((one) => one.name)).toEqual(['Robin']);
    });
    await elsewhere.addNote(shared, trip.id, { title: 'Day 2', sectionKind: 'day' });
    await vi.waitFor(() => {
      expect(store.snapshot?.notes.map((note) => note.title)).toContain('Day 2');
    });
  });

  it('reads again when a note is written in its room, and leaves the room as it is', async () => {
    const { world, readerId, backend, shared } = makeEnv();
    const trip = await createTrip(backend, shared, { title: 'Ridge', visibility: 'open' });
    const store = await openStore(backend, shared, trip.id);
    const day = store.snapshot?.notes.find((note) => note.sectionKind === 'day');
    if (!day) throw new Error('no day note');
    // Another tab writes the day in its room; the server tells the trip of the note's page.
    const lost: string[] = [];
    const room = new MemoryBackend(world, readerId).openDoc(shared, trip.id, day.id, {
      state: () => undefined,
      discarded: (why) => lost.push(why),
    });
    await vi.waitFor(() => {
      expect(room.state.status).toBe('joined');
    });
    const doc = room.state.doc;
    if (!doc) throw new Error('joined without a document');
    const line = new Y.XmlElement('paragraph');
    line.insert(0, [new Y.XmlText('10:00 Tower 37.5512, 126.9882')]);
    const body = doc.getXmlFragment(FIELD);
    body.insert(body.length, [line]);
    await vi.waitFor(() => {
      expect(room.state.pending).toBe(false);
    });
    roomsOf(world).flush();

    await vi.waitFor(() => {
      expect(
        store.snapshot?.extractedPlaces.map((place) => [place.noteId, place.label, place.time]),
      ).toEqual([[day.id, 'Tower', '10:00']]);
    });
    expect(lost).toEqual([]);
    expect(room.state.status).toBe('joined');
    room.close();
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
        members: () => Promise.resolve([]),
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
        members: () => Promise.resolve([]),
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

  it('takes a refused change off the trip at once, even when the read after it fails', async () => {
    const { backend, shared } = makeEnv();
    const real = await backend.trips();
    const trip = await createTrip(backend, shared, { title: 'Ridge', visibility: 'open' });
    const made = await real.add(shared, trip.id, 'travelers', { name: 'Robin' });
    let reads = 0;
    let finish: (() => void) | undefined;
    // The first read answers; the rest fail (offline). A name is taken late, a role never.
    const offline = {
      snapshot: (...args: Parameters<Trips['snapshot']>) => {
        reads += 1;
        return reads === 1 ? real.snapshot(...args) : Promise.reject(new Error('offline'));
      },
      patch: (_w: string, _t: string, _l: string, _id: string, patch: { name?: string }) =>
        patch.name
          ? new Promise((resolve) => {
              finish = () => {
                resolve({});
              };
            })
          : Promise.reject(new Error('refused')),
    } as unknown as Trips;
    const store = await openStore(stubBackend(offline), shared, trip.id);
    const named = store.patch('travelers', made.id, { name: 'Robin K.' });
    const refused = await store
      .patch('travelers', made.id, { role: 'Driver' })
      .catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(Error);
    const shown = () => store.snapshot?.travelers.find((one) => one.id === made.id);
    // The refused role is gone; the name still on its way stays.
    expect(shown()?.role).toBe('');
    expect(shown()?.name).toBe('Robin K.');
    finish?.();
    await named;
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(shown()?.name).toBe('Robin K.');
    expect(store.status).toBe('ready');
  });

  it('has the settlement behind a change of the money until the trip is read again', async () => {
    const { backend, shared } = makeEnv();
    const real = await backend.trips();
    const trip = await createTrip(backend, shared, { title: 'Dunes', visibility: 'open' });
    const robin = await real.add(shared, trip.id, 'travelers', { name: 'Robin' });
    const taxi = await real.add(shared, trip.id, 'expenses', {
      title: 'Taxi',
      amountMinor: 900,
      currency: 'KRW',
      expenseDate: '2031-05-01',
      paidByTravelerId: robin.id,
    });
    // The first read answers; each after it is held until it is let go, or fails.
    const held: { answer: () => void; fail: () => void }[] = [];
    let reads = 0;
    const slow = {
      snapshot: async (...args: Parameters<Trips['snapshot']>) => {
        reads += 1;
        if (reads > 1) {
          await new Promise<void>((resolve, reject) => {
            held.push({
              answer: resolve,
              fail: () => {
                reject(new Error('offline'));
              },
            });
          });
        }
        return real.snapshot(...args);
      },
      remove: (...args: Parameters<Trips['remove']>) => real.remove(...args),
      add: (...args: Parameters<Trips['add']>) => real.add(...args),
      putSettings: (...args: Parameters<Trips['putSettings']>) => real.putSettings(...args),
      patchNote: (...args: Parameters<Trips['patchNote']>) => real.patchNote(...args),
    } as unknown as Trips;
    const store = await openStore(stubBackend(slow), shared, trip.id);
    const read = async (count: number) => {
      await vi.waitFor(() => {
        expect(held).toHaveLength(count);
      });
      return held[count - 1] ?? expect.fail('no read');
    };
    const shown = (): TripSnapshot | undefined => store.snapshot;
    const total = () => shown()?.settlement.totalHomeMinor;
    expect(store.settlementState).toBe('current');
    expect(total()).toBe(900);

    // The write is done and nothing is pending, but the read after it is still on its way.
    await store.remove('expenses', taxi.id);
    expect(store.pending).toBe(0);
    expect(shown()?.expenses).toEqual([]);
    expect(total()).toBe(900);
    expect(store.settlementState).toBe('updating');
    (await read(1)).answer();
    await vi.waitFor(() => {
      expect(store.settlementState).toBe('current');
    });
    expect(total()).toBe(0);

    // A read that fails leaves it behind, until one asked for again answers.
    await store.setRate('USD', 1_600);
    (await read(2)).fail();
    await vi.waitFor(() => {
      expect(store.settlementState).toBe('unread');
    });
    const again = store.load();
    expect(store.settlementState).toBe('updating');
    (await read(3)).answer();
    await again;
    expect(store.settlementState).toBe('current');

    // A read that another change overtakes does not tell.
    const adding = store.add('travelers', { name: 'Sam' });
    expect(store.settlementState).toBe('updating');
    await adding;
    const overtaken = await read(4);
    const renaming = store.add('travelers', { name: 'Kit' });
    overtaken.answer();
    await renaming;
    expect(store.settlementState).toBe('updating');
    (await read(5)).answer();
    await vi.waitFor(() => {
      expect(store.settlementState).toBe('current');
    });

    // A note's title is no part of the money.
    const [note] = shown()?.notes ?? [];
    if (!note) throw new Error('no note');
    await store.patchNote(note.id, { title: 'Dunes at noon' });
    expect(store.settlementState).toBe('current');
  });

  it('saves rates one after another, each over the rates saved before it', async () => {
    const { backend, shared } = makeEnv();
    const real = await backend.trips();
    const trip = await createTrip(backend, shared, { title: 'Bay', visibility: 'open' });
    const sent: Record<string, number>[] = [];
    let release: (() => void) | undefined;
    const slow = {
      snapshot: (...args: Parameters<Trips['snapshot']>) => real.snapshot(...args),
      putSettings: async (
        workspaceId: string,
        tripId: string,
        update: { exchangeRates: Record<string, number> },
      ) => {
        sent.push({ ...update.exchangeRates });
        if (sent.length === 1) await new Promise<void>((resolve) => (release = resolve));
        return real.putSettings(workspaceId, tripId, update);
      },
    } as unknown as Trips;
    const store = await openStore(stubBackend(slow), shared, trip.id);
    const usd = store.setRate('USD', 1350);
    const jpy = store.setRate('JPY', 9.1);
    await vi.waitFor(() => {
      expect(release).toBeDefined();
    });
    // The second waits for the first, rather than racing it with a map that lacks USD.
    expect(sent).toEqual([{ USD: 1350 }]);
    release?.();
    await Promise.all([usd, jpy]);
    expect(sent[1]).toEqual({ USD: 1350, JPY: 9.1 });
    expect((await real.snapshot(shared, trip.id)).settings.exchangeRates).toEqual({
      USD: 1350,
      JPY: 9.1,
    });
  });

  it('asks again who may edit when the sharing of the trip changes', async () => {
    const { backend, shared } = makeEnv();
    const real = await backend.trips();
    const trip = await createTrip(backend, shared, { title: 'Pier', visibility: 'open' });
    let tell: ((change: { kind: string }) => void) | undefined;
    let currentCanEdit = true;
    let asked = 0;
    const syncedTrips: Trips = {
      ...real,
      snapshot: async (workspaceId, tripId, signal) => {
        const snap = await real.snapshot(workspaceId, tripId, signal);
        return { ...snap, permissions: { ...snap.permissions, canEdit: currentCanEdit } };
      },
    };
    const store = await openStore(
      stubBackend(
        syncedTrips,
        () => {
          asked += 1;
          currentCanEdit = asked % 2 === 0;
          return Promise.resolve({ canEdit: currentCanEdit, canShare: false });
        },
        (listen) => (tell = listen),
      ),
      shared,
      trip.id,
    );
    await vi.waitFor(() => {
      expect(store.permissions).toBeDefined();
    });
    // Initial permissions come directly from the snapshot without a redundant `myPermissions` call.
    expect(asked).toBe(0);
    expect(store.canEdit).toBe(true);
    tell?.({ kind: 'container' });
    await vi.waitFor(() => {
      expect(store.canEdit).toBe(false);
    });
    // A role change (the members heard changed) refreshes permissions again.
    tell?.({ kind: 'members' });
    await vi.waitFor(() => {
      expect(store.canEdit).toBe(true);
    });
    // So is a role in the workspace (the reader's own, as told).
    tell?.({ kind: 'workspaceRole' });
    await vi.waitFor(() => {
      expect(store.canEdit).toBe(false);
    });
    expect(asked).toBe(3);
  });

  it('asks for the trip chunk again after it failed to load', async () => {
    const { backend, shared } = makeEnv();
    const real = await backend.trips();
    const trip = await createTrip(backend, shared, { title: 'Cove', visibility: 'open' });
    let tries = 0;
    const flaky = {
      ...stubBackend(real),
      trips: () => {
        tries += 1;
        return tries === 1 ? Promise.reject(new Error('offline')) : Promise.resolve(real);
      },
    } as unknown as Backend;
    const store = new TripStore(flaky, shared, trip.id);
    store.open();
    await vi.waitFor(() => {
      expect(store.status).toBe('failed');
    });
    await store.load();
    expect(store.status).toBe('ready');
    expect(tries).toBe(2);
    store.close();
  });

  it('optimistically clears startDate, endDate, and budgetHomeMinor and inserts added notes before reload', async () => {
    const { backend, shared } = makeEnv();
    const real = await backend.trips();
    const trip = await createTrip(backend, shared, {
      title: 'Clearing & Add',
      visibility: 'open',
      startDate: '2031-06-01',
      endDate: '2031-06-03',
    });
    await real.putSettings(shared, trip.id, { budgetHomeMinor: 250_000 });
    let allowReload: (() => void) | undefined;
    let reads = 0;
    const delayed: Trips = {
      ...real,
      snapshot: (...args: Parameters<Trips['snapshot']>) => {
        reads += 1;
        if (reads === 1) return real.snapshot(...args);
        return new Promise<TripSnapshot>((resolve) => {
          allowReload = () => {
            void real.snapshot(...args).then(resolve);
          };
        });
      },
      putSettings: (...args: Parameters<Trips['putSettings']>) => real.putSettings(...args),
      addNote: (...args: Parameters<Trips['addNote']>) => real.addNote(...args),
    };
    const store = await openStore(stubBackend(delayed), shared, trip.id);
    expect(store.snapshot?.settings.budgetHomeMinor).toBe(250_000);

    // Clearing startDate, endDate, and budgetHomeMinor reflects immediately before reload completes.
    const clearing = store.putSettings({
      startDate: null,
      endDate: null,
      budgetHomeMinor: null,
    });
    expect(store.snapshot?.settings.startDate).toBeNull();
    expect(store.snapshot?.settings.endDate).toBeNull();
    expect(store.snapshot?.settings.budgetHomeMinor).toBeNull();
    await clearing;

    // Adding a day inserts it into snapshot.notes immediately upon resolution, before slow reload finishes.
    const lastDay = store.snapshot?.notes.filter((n) => n.sectionKind === 'day').at(-1);
    const made = await store.addNote({
      title: 'Day 4',
      sectionKind: 'day',
      dayDate: '2031-06-04',
      after: lastDay?.id,
    });
    expect(store.snapshot?.notes.some((n) => n.id === made.id)).toBe(true);
    allowReload?.();
  });
});

describe('a trip copied and exported in memory', () => {
  it('copies a trip with its notes, so that the copy opens', async () => {
    const { backend, shared } = makeEnv();
    const trips = await backend.trips();
    const trip = await createTrip(backend, shared, { title: 'Delta', visibility: 'open' });
    await trips.addNote(shared, trip.id, { title: 'Lookout day', sectionKind: 'day' });
    const copy = await backend.duplicateContainer(trip.id, false, shared);
    const read = await trips.snapshot(shared, copy.id);
    const original = await trips.snapshot(shared, trip.id);
    expect(read.notes.map((one) => one.title)).toEqual(original.notes.map((one) => one.title));
    expect(read.settings.containerId).toBe(copy.id);
    expect(read.notes[0]?.tripId).toBe(copy.id);
  });

  it('writes GPX in its namespace and events with a stamp and an end only after the start', async () => {
    const { backend, shared } = makeEnv();
    const trips = await backend.trips();
    const trip = await createTrip(backend, shared, {
      title: 'Hills',
      visibility: 'open',
      startDate: '2031-05-01',
    });
    const day = (await trips.snapshot(shared, trip.id)).notes.find((n) => n.sectionKind === 'day');
    if (!day) throw new Error('no day note');
    await trips.patchNote(shared, trip.id, day.id, {
      readAt: day.updatedAt,
      body: {
        type: 'doc',
        content: [
          {
            type: 'paragraph',
            content: [
              { type: 'text', text: '09:00 Pass' },
              { type: 'hardBreak' },
              { type: 'text', text: 'View 33.4000, 126.5000' },
            ],
          },
        ],
      },
    });
    const snapshot = await trips.snapshot(shared, trip.id);
    expect(exportText(snapshot, 'gpx')).toContain('xmlns="http://www.topografix.com/GPX/1/1"');
    const ics = exportText(snapshot, 'ics');
    expect(ics).toMatch(/\r\nDTSTAMP:\d{8}T\d{6}Z\r\n/);
    expect(ics).toContain('DTSTART:20310501T090000');
    expect(ics).not.toContain('DTEND');
    expect(ics).toContain('SUMMARY:Pass View');
  });
});
