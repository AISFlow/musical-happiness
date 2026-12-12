/**
 * The trips of a workspace in its lists (`modulesOf`): read from memory with
 * its boards, wikis, diaries and courses whenever the workspace is entered (the
 * server's entry holds them). The reader's own is filed in the sidebar,
 * another's open one waits to be joined, and another's private one, a deleted
 * one and a template are not there. A backend without trips lists none, and
 * enters all the same.
 */
import { describe, expect, it } from 'vitest';

import { BackendError, type Backend } from '$lib/state/backend.ts';
import { readerOf } from '$lib/state/memberships.svelte.ts';
import { openToJoinOf } from '$lib/state/order.ts';
import { createTrip } from '$lib/state/trip.svelte.ts';
import { modulesOf } from '$lib/state/workspace-entry.ts';

import { settle, setup } from './support.ts';

const ids = (containers: readonly { id: string }[]): string[] =>
  containers.map((one) => one.id).sort();

/** Two trips of the reader's and three of another's in the world's workspace. */
async function withTrips() {
  const made = setup();
  const { backend, other, world } = made;
  const shared = world.workspace.id;
  const mine = await createTrip(backend, shared, { title: 'Coast', visibility: 'private' });
  const gone = await createTrip(backend, shared, { title: 'Gone', visibility: 'open' });
  await backend.deleteContainer(gone.id);
  const theirs = await createTrip(other, shared, { title: 'Hills', visibility: 'open' });
  const secret = await createTrip(other, shared, { title: 'Secret', visibility: 'private' });
  const template = await createTrip(other, shared, { title: 'Pattern', visibility: 'open' });
  const kept = world.containers.get(template.id);
  if (kept) kept.isTemplate = true;
  return { ...made, shared, mine, theirs, secret, gone, template };
}

describe('the trips of a workspace in memory', () => {
  it('are the reader’s own and the open ones of others, without the deleted or templates', async () => {
    const { backend, shared, mine, theirs } = await withTrips();
    const listed = await backend.tripList(shared);
    expect(ids(listed)).toEqual(ids([mine, theirs]));
    expect(listed.every((one) => one.kind === 'trip')).toBe(true);
  });

  it('are refused in a workspace the reader is not in, and when the call fails', async () => {
    const { backend, shared } = await withTrips();
    await expect(backend.tripList('nowhere')).rejects.toMatchObject({ status: 404 });
    backend.failNext('tripList', new BackendError(500));
    await expect(backend.tripList(shared)).rejects.toMatchObject({ status: 500 });
  });

  it('come into the lists of the workspace as it is entered', async () => {
    const { workspace, mine, theirs, secret, gone, template } = await withTrips();
    await workspace.load();
    const containers = ids(workspace.containers);
    expect(containers).toEqual(expect.arrayContaining([mine.id, theirs.id]));
    for (const absent of [secret, gone, template]) expect(containers).not.toContain(absent.id);

    // The reader's own is filed; another's open one waits at the foot to be joined.
    const filed = workspace.sidebar.flatMap((entry) => entry.containers);
    expect(ids(filed)).toContain(mine.id);
    expect(ids(filed)).not.toContain(theirs.id);
    const waiting = openToJoinOf(
      workspace.categories,
      workspace.containers,
      workspace.locale,
      readerOf(workspace),
    );
    expect(ids(waiting)).toContain(theirs.id);
    expect(ids(waiting)).not.toContain(mine.id);
  });

  it('made by another while the reader is elsewhere are there once the workspace is entered again', async () => {
    const { workspace, other, world } = setup();
    await workspace.load();
    const later = await createTrip(other, world.workspace.id, {
      title: 'Later',
      visibility: 'open',
    });
    expect(ids(workspace.containers)).not.toContain(later.id);
    await workspace.enter(world.workspace.id, true);
    expect(ids(workspace.containers)).toContain(later.id);
  });
});

describe('the trips of a workspace to a guest of it, in memory', () => {
  it('are those it was added to, open or private, and no other open one, entered again and resynced', async () => {
    const { workspace, backend, other, world } = setup();
    const shared = world.workspace.id;
    world.workspaceGuests.add(backend.userId);
    const unjoined = await createTrip(other, shared, { title: 'Unjoined', visibility: 'open' });
    const open = await createTrip(other, shared, { title: 'Harbor', visibility: 'open' });
    const secret = await createTrip(other, shared, { title: 'Inland', visibility: 'private' });
    for (const invited of [open, secret]) {
      await other.addMember(invited.id, backend.userId, 'viewer');
    }
    expect(ids(await backend.tripList(shared))).toEqual(ids([open, secret]));

    const listed = (): void => {
      expect(workspace.info?.role).toBe('guest');
      expect(ids(workspace.containers)).toEqual(expect.arrayContaining(ids([open, secret])));
      expect(ids(workspace.containers)).not.toContain(unjoined.id);
      const shown = ids(workspace.sidebar.flatMap((entry) => entry.containers));
      expect(shown).toEqual(expect.arrayContaining(ids([open, secret])));
      expect(shown).not.toContain(unjoined.id);
    };
    await workspace.load();
    listed();
    await workspace.enter(shared, true);
    listed();
    world.tellUsers([backend.userId], { kind: 'resync' });
    await settle();
    listed();
  });
});

describe('modulesOf', () => {
  it('asks for the trips beside the rest, and a backend without them lists none', async () => {
    const { backend, world, mine } = await withTrips();
    const listed = await modulesOf(backend, world.workspace);
    expect(ids(listed)).toContain(mine.id);

    // A backend of the lists alone, as one without trips is.
    const withoutTrips = {
      boards: (id: string) => backend.boards(id),
      wiki: backend.wiki,
      course: backend.course,
    } as unknown as Backend;
    const without = await modulesOf(withoutTrips, world.workspace);
    expect(without.some((one) => one.kind === 'trip')).toBe(false);
    expect(without.length).toBeGreaterThan(0);
  });
});
