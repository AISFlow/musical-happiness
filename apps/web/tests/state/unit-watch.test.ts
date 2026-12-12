/**
 * Whether the reader watches an open unit (`UnitStore.setWatching`) and the
 * course's list of what they watch (`CourseStore.isWatchingUnit`), as a switch's
 * request and a reading of the list land in either order, on the backend in
 * memory: the switch shows at once, what the server last took wins, and a
 * switch it refuses goes back with a report, the unit left or not.
 */
import { describe, expect, it, vi } from 'vitest';

import { BackendError } from '$lib/state/backend.ts';
import { CourseStore } from '$lib/state/course.svelte.ts';

import { settle, setup } from './support.ts';

/** A promise and the hands that settle it, for a request held until the test lets it go. */
function held<T>() {
  let resolve: (value: T) => void = () => undefined;
  let reject: (reason: unknown) => void = () => undefined;
  const promise = new Promise<T>((done, refuse) => {
    resolve = done;
    reject = refuse;
  });
  return { promise, resolve, reject };
}

/** A course of two units in the shared workspace, the first open: its writer watches it. */
async function openFirstUnit() {
  const made = setup();
  let resync: () => void = () => undefined;
  const watchContainer = made.backend.watchContainer.bind(made.backend);
  made.backend.watchContainer = (id, listener) => {
    resync = () => {
      listener({ kind: 'resync' });
    };
    return watchContainer(id, listener);
  };
  await made.workspace.load();
  const courses = made.backend.course;
  const course = await courses.createCourse(made.world.workspace.id, {
    title: 'Watched',
    visibility: 'open',
  });
  const first = await courses.createUnit(course.id, { kind: 'unit', title: 'First' });
  const second = await courses.createUnit(course.id, { kind: 'unit', title: 'Second' });
  const store = new CourseStore(made.workspace, course.id);
  await store.load();
  const shown = store.showUnit(first.id);
  await settle();
  if (!shown) throw new Error('the first unit did not open');
  expect(shown.watching).toBe(true);
  const workspaceId = made.world.workspace.id;
  const meId = made.workspace.me?.id ?? '';
  return {
    ...made,
    courses,
    store,
    shown,
    /** What the server says of the first unit. */
    watchedOnServer: async () => (await courses.watching(workspaceId, meId)).includes(first.id),
    /** The list as the server says it now, as a reading answers it later. */
    listNow: () => courses.watching(workspaceId, meId),
    /** The connection comes back: the course forgets the list, and the open unit reads it again. */
    resync: () => {
      resync();
    },
    /** Leaves the first unit for the second, which closes the first. */
    async leaveFirst(): Promise<void> {
      store.showUnit(second.id);
      await settle();
    },
    /** Leaves the first unit for the second and comes back: what the course's list says of it. */
    async reopenFirst(): Promise<boolean | undefined> {
      store.showUnit(second.id);
      await settle();
      const back = store.showUnit(first.id);
      await settle();
      return back?.watching;
    },
  };
}

describe('watching an open unit', () => {
  it('goes back in the course’s list too, and is told, when refused after the unit was left', async () => {
    const t = await openFirstUnit();
    const answer = held<undefined>();
    vi.spyOn(t.courses, 'unwatchUnit').mockReturnValueOnce(answer.promise);
    const switching = t.shown.setWatching(false);
    expect(t.shown.watching).toBe(false);
    await t.leaveFirst();

    answer.reject(new BackendError(500, { detail: 'down' }));
    await switching;
    expect(t.workspace.problems).toHaveLength(1);
    expect(await t.watchedOnServer()).toBe(true);
    expect(await t.reopenFirst()).toBe(true);
    t.store.close();
  });

  it('tells nothing of a refusal that lands after the course was closed', async () => {
    const t = await openFirstUnit();
    const answer = held<undefined>();
    vi.spyOn(t.courses, 'unwatchUnit').mockReturnValueOnce(answer.promise);
    const switching = t.shown.setWatching(false);
    t.store.close();

    // A session that ended meanwhile: the workspace has moved on and stays signed in.
    answer.reject(new BackendError(401, { detail: 'late' }));
    await switching;
    await settle();
    expect(t.workspace.status).toBe('ready');
    expect(t.workspace.problems).toHaveLength(0);
  });

  it('keeps a switch made while the course reads its list again, whatever the reading says', async () => {
    const t = await openFirstUnit();
    const before = await t.listNow();
    const reading = held<string[]>();
    vi.spyOn(t.courses, 'watching').mockReturnValueOnce(reading.promise);
    t.resync();
    await settle();

    await t.shown.setWatching(false);
    expect(t.shown.watching).toBe(false);
    // Read before the switch reached the server, answered after.
    reading.resolve(before);
    await settle();
    expect(t.shown.watching).toBe(false);
    expect(await t.watchedOnServer()).toBe(false);
    expect(await t.reopenFirst()).toBe(false);
    t.store.close();
  });

  it('keeps a switch on its way when the list is read meanwhile and answered first', async () => {
    const t = await openFirstUnit();
    const sent = held<undefined>();
    const unwatch = t.courses.unwatchUnit.bind(t.courses);
    vi.spyOn(t.courses, 'unwatchUnit').mockImplementationOnce(async (...args) => {
      await sent.promise;
      await unwatch(...args);
    });
    const switching = t.shown.setWatching(false);
    // Read while the switch is on its way: the server still says it is watched.
    t.resync();
    await settle();
    expect(t.shown.watching).toBe(false);

    sent.resolve(undefined);
    await switching;
    await settle();
    expect(t.shown.watching).toBe(false);
    expect(await t.watchedOnServer()).toBe(false);
    expect(await t.reopenFirst()).toBe(false);
    t.store.close();
  });
});
