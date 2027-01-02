/**
 * The store of an open course (`state/course.svelte.ts`) over the backend in
 * memory: loads chapters and units as a 2-level tree, joins open courses,
 * follows live updates from others, undoes creation/rename/move/delete, and
 * rejects non-course container IDs.
 */
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';

import { pageRows } from '$lib/logic/page-tree.ts';
import type { ContainerMember } from '$lib/logic/wire.ts';
import { keepVersion, unitVersions } from '$lib/features/card/body-versions.svelte.ts';
import {
  BackendError,
  READ_ONLY_PERMISSIONS,
  type Change,
  type ContainerPermissions,
} from '$lib/state/backend.ts';
import type { CourseUnit } from '$lib/state/course-types.ts';
import { CourseStore } from '$lib/state/course.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

import { held, holdNext } from '../support/held.ts';
import { settle, setup, text } from './support.ts';
import { watched } from './watched.svelte.ts';

const opened: CourseStore[] = [];
afterEach(() => {
  for (const store of opened.splice(0)) store.close();
});

/** A store of the course, not yet loaded, closed when the test ends. */
function storeOf(workspace: Workspace, courseId: string): CourseStore {
  const store = new CourseStore(workspace, courseId);
  opened.push(store);
  return store;
}

/** A course open to its owner, and `add` for a unit the store hears of only. */
async function openCourse(visibility: 'open' | 'private' = 'private') {
  const made = setup();
  await made.workspace.load();
  const { id: courseId } = await made.backend.course.createCourse(made.world.workspace.id, {
    title: 'Onboarding',
    visibility,
  });
  const store = storeOf(made.workspace, courseId);
  await store.load();
  const add = (title: string): Promise<CourseUnit> =>
    made.backend.course.createUnit(courseId, { kind: 'unit', title });
  return { ...made, courseId, store, add };
}
type Course = Awaited<ReturnType<typeof openCourse>>;

/** The same course for the other person, an editor of it where `joined`; not yet loaded. */
async function forOther(made: Course, joined: 'joined' | 'not joined') {
  if (joined === 'joined') {
    await made.backend.addMember(made.courseId, made.other.userId, 'editor');
  }
  const workspace = new Workspace({ backend: made.other, locale: () => 'en' });
  await workspace.load();
  return { workspace, store: storeOf(workspace, made.courseId) };
}

/** The other person writes the body of a unit of the course. */
async function theyWrite(made: Course, unitId: string, body: string): Promise<void> {
  const { updatedAt } = await made.other.course.unit(made.courseId, unitId);
  await made.other.course.patchUnit(made.courseId, unitId, {
    body: text(body),
    readAt: updatedAt,
  });
}

const roleOfOther = (made: Course, role: 'viewer' | 'commenter' | 'editor'): Promise<unknown> =>
  made.backend.setMemberRole(made.courseId, made.other.userId, role);

const titles = (store: CourseStore): string[] =>
  pageRows<CourseUnit>(store.tree, () => true).map(
    (row) =>
      `${'  '.repeat(row.depth)}${row.page.kind === 'chapter' ? '[C] ' : ''}${row.page.title}`,
  );

const ids = (store: CourseStore): string[] => store.units.map((unit) => unit.id);

const progress = ({ progress: { completedUnits, totalUnits, percent } }: CourseStore): number[] => [
  completedUnits,
  totalUnits,
  percent,
];

/** The unit `id` opened in `store`, once its first reading has ended. */
async function openedUnit(store: CourseStore, id: string) {
  const shown = store.showUnit(id);
  await settle();
  return shown;
}

/** What a reader sees of the way into the course. */
const entry = ({ status, joinable, canEdit }: CourseStore) => ({ status, joinable, canEdit });

/** Everything `entry` shows from now on, in turn. */
function entriesOf(store: CourseStore) {
  const seen: ReturnType<typeof entry>[] = [];
  onTestFinished(
    watched(() => {
      seen.push(entry(store));
    }),
  );
  seen.length = 0;
  return seen;
}

describe('an open course', () => {
  it('reads the course, its chapters and units as a tree, and the reader’s role', async () => {
    const made = await openCourse();
    const { id: parentId } = await made.backend.course.createUnit(made.courseId, {
      kind: 'chapter',
      title: 'Chapter 1',
    });
    await made.backend.course.createUnit(made.courseId, {
      kind: 'unit',
      title: 'Unit 1',
      parentId,
    });
    const store = storeOf(made.workspace, made.courseId);
    await store.load();
    expect(store.status).toBe('ready');
    expect(store.course?.title).toBe('Onboarding');
    expect(titles(store)).toEqual(['[C] Chapter 1', '  Unit 1']);
    expect([store.role, store.canEdit, store.canManage]).toEqual(['admin', true, true]);
  });

  it('reports missing when given a board ID instead of a course ID', async () => {
    const { workspace, backend, world } = setup();
    await workspace.load();
    const [board] = await backend.boards(world.workspace.id);
    if (!board) throw new Error('the seed has no board');
    const store = storeOf(workspace, board.id);
    await store.load();
    expect([store.missing, store.status]).toEqual([true, 'failed']);
  });

  it('reads an open course unjoined and lets a workspace member join as commenter by default', async () => {
    const { store } = await forOther(await openCourse('open'), 'not joined');
    await store.load();
    expect(store.missing).toBe(false);
    expect(entry(store)).toEqual({ status: 'ready', joinable: true, canEdit: false });
    expect(await store.join()).toBe(true);
    expect(entry(store)).toEqual({ status: 'ready', joinable: false, canEdit: false });
    expect([store.role, store.permissions.canComment]).toEqual(['commenter', true]);
  });

  it('creates, moves, deletes, and undoes chapters and units', async () => {
    const { store, workspace } = await openCourse();
    const ch = await store.createUnit({ kind: 'chapter', title: 'Part 1' });
    const u1 = await store.createUnit({ kind: 'unit', title: 'Lesson 1', parentId: ch?.id });
    const u2 = await store.createUnit({ kind: 'unit', title: 'Lesson 2' });
    if (!ch || !u1 || !u2) throw new Error('expected units');
    expect(titles(store)).toEqual(['[C] Part 1', '  Lesson 1', 'Lesson 2']);

    await store.moveUnit(u2.id, { parentId: ch.id });
    expect(titles(store)).toEqual(['[C] Part 1', '  Lesson 1', '  Lesson 2']);
    await workspace.undoLast();
    expect(titles(store)).toEqual(['[C] Part 1', '  Lesson 1', 'Lesson 2']);

    const shown = await openedUnit(store, u1.id);
    expect(shown?.status).toBe('ready');

    await store.deleteUnit(ch.id);
    expect(titles(store)).toEqual(['Lesson 2']);
    expect(shown?.removed).toEqual({ by: 'reader', title: 'Lesson 1' });
    await workspace.undoLast();
    expect(titles(store)).toEqual(['[C] Part 1', '  Lesson 1', 'Lesson 2']);
  });

  it('follows live changes made by another editor', async () => {
    const { store, backend, other, courseId } = await openCourse();
    await backend.addMember(courseId, other.userId, 'editor');
    const ch = await other.course.createUnit(courseId, { kind: 'chapter', title: 'Their Chapter' });
    const u = await other.course.createUnit(courseId, {
      kind: 'unit',
      title: 'Their Unit',
      parentId: ch.id,
    });
    await settle();
    expect(titles(store)).toEqual(['[C] Their Chapter', '  Their Unit']);

    const shown = await openedUnit(store, u.id);
    await other.course.deleteUnit(courseId, ch.id);
    await settle();
    expect(titles(store)).toEqual([]);
    expect(shown?.missing).toBe(true);
    expect(shown?.removed).toEqual({ by: 'others', title: 'Their Unit' });
  });

  it('loads unit comments, receives live comment changes, toggles watching, and updates reference titles', async () => {
    const { store, workspace, backend, other, courseId } = await openCourse('open');
    await backend.addMember(courseId, other.userId, 'editor');
    const ch = await store.createUnit({ kind: 'chapter', title: 'Ch 1' });
    const u = await store.createUnit({ kind: 'unit', title: 'Unit A', parentId: ch?.id });
    if (!ch || !u) throw new Error('expected unit');

    const shown = await openedUnit(store, u.id);
    if (!shown) throw new Error('expected open unit');
    expect([shown.status, shown.comments.status]).toEqual(['ready', 'ready']);
    expect([shown.canWatch, shown.watching]).toEqual([true, true]);

    // Toggle watching off and back on.
    for (const watching of [false, true]) {
      await shown.setWatching(watching);
      expect(shown.watching).toBe(watching);
    }

    // Add comment, receive live comment from other, delete and undo.
    const commentIds = (): string[] => shown.comments.comments.map((c) => c.id);
    expect(await shown.comments.addComment(text('Mine'))).toBe(true);
    const theirs = await other.course.createComment(courseId, u.id, text('Theirs'));
    await settle();
    expect(commentIds()).toContain(theirs.id);

    const mine = commentIds().find((id) => id !== theirs.id);
    if (!mine) throw new Error('expected own comment');
    await shown.comments.deleteComment(mine);
    expect(commentIds()).not.toContain(mine);
    await workspace.undoLast();
    expect(commentIds()).toContain(mine);

    // Keep version works once room is open and writable.
    expect(await keepVersion(unitVersions(shown))).toBe('notNow');

    // ReferenceTitles tracks live renames of units.
    const known = referenceTitles(workspace);
    expect(known.of(u.id)).toBeUndefined();
    await settle();
    expect(known.of(u.id)).toMatchObject({ id: u.id, kind: 'unit', title: 'Unit A' });
    await store.changeUnitTitle(u.id, 'Unit A Renamed');
    await settle();
    expect(known.of(u.id)?.title).toBe('Unit A Renamed');
  });

  it('closes and clears the open unit when the course is deleted or access is revoked, and opens a fresh store on recovery', async () => {
    const made = await openCourse('private');
    const unit = await made.add('Lesson 1');
    const { store } = await forOther(made, 'joined');
    await store.load();
    const firstOpen = await openedUnit(store, unit.id);
    expect(firstOpen?.status).toBe('ready');

    // A containerDeleted event on a private course marks it missing and drops openUnit.
    await made.backend.deleteContainer(made.courseId);
    await settle();
    expect(store.missing).toBe(true);
    expect(store.openUnit).toBeUndefined();

    // Restoring the course and reloading creates a fresh UnitStore instead of reusing the stale one.
    await made.backend.restoreContainer(made.courseId);
    await store.load();
    expect(store.missing).toBe(false);
    const secondOpen = await openedUnit(store, unit.id);
    expect(secondOpen).toBeDefined();
    expect(secondOpen).not.toBe(firstOpen);
    expect(secondOpen?.status).toBe('ready');

    // A 404/403 on reload (e.g., member removed) also marks missing and clears openUnit.
    await made.backend.removeMember(made.courseId, made.other.userId);
    await store.load();
    expect(store.missing).toBe(true);
    expect(store.openUnit).toBeUndefined();
  });

  it('reports 401 session expiry on course resync and unit refresh', async () => {
    const { workspace, backend, courseId, add } = await openCourse();
    const unit = await add('Unit 1');
    let emit: ((change: Change) => void) | undefined;
    const watch = backend.watchContainer.bind(backend);
    backend.watchContainer = (id, listener) => {
      emit = listener;
      return watch(id, listener);
    };
    const store = storeOf(workspace, courseId);
    await store.load();
    const open = await openedUnit(store, unit.id);
    expect(open?.status).toBe('ready');

    // 401 during UnitStore.refresh() reports session expiration to Workspace.
    const expired = new BackendError(401, { detail: 'expired' });
    vi.spyOn(backend.course, 'unit').mockRejectedValue(expired);
    await open?.refresh();
    expect(workspace.status).toBe('signedOut');

    // Reset workspace status and verify 401 during CourseStore resync also reports it.
    workspace.status = 'ready';
    const container = vi.spyOn(backend, 'container').mockRejectedValue(expired);
    emit?.({ kind: 'resync' });
    await settle();
    expect(workspace.status).toBe('signedOut');

    // A late 401 from resync after store.close() must not sign out the workspace.
    workspace.status = 'ready';
    const late = holdNext(container);
    emit?.({ kind: 'resync' });
    store.close();
    late.refuse(new BackendError(401, { detail: 'late' }));
    await settle();
    expect(workspace.status).toBe('ready');
  });

  it('does not evict an open course when a member is removed, and tears down openUnit on join 404', async () => {
    const made = await openCourse('open');
    const unit = await made.add('Open Unit');
    const { workspace, store } = await forOther(made, 'joined');
    const evictSpy = vi.spyOn(workspace, 'evictContainer');
    await store.load();
    await openedUnit(store, unit.id);

    // Removing the member from an open course keeps it readable (joinable) without eviction.
    await made.backend.removeMember(made.courseId, made.other.userId);
    await settle();
    expect(store.joinable).toBe(true);
    expect(evictSpy).not.toHaveBeenCalled();

    // If the course disappears before join() finishes, join() evicts and tears down openUnit.
    made.other.joinContainer = () => Promise.reject(new BackendError(404, { detail: 'gone' }));
    expect(await store.join()).toBe(false);
    expect([store.missing, store.status, store.openUnit]).toEqual([true, 'failed', undefined]);
    expect(evictSpy).toHaveBeenCalledWith(made.courseId);
  });

  it('does not resurrect units deleted via blocksDeleted while load() is in flight, and lists an open course on load', async () => {
    const made = await openCourse('open');
    const keep = await made.add('Keep Unit');
    const gone = await made.add('Deleted During Load');
    const { workspace, store } = await forOther(made, 'not joined');

    // A pre-delete snapshot of `units` that resolves AFTER `blocksDeleted` arrives.
    const staleSnapshot = await made.other.course.units(made.courseId);
    const units = holdNext(vi.spyOn(made.other.course, 'units'));

    // Simulate opening an open course created after `workspace.containers` was loaded.
    workspace.containers = workspace.containers.filter((c) => c.id !== made.courseId);
    const loading = store.load();
    await settle();

    // Delete `gone` while `load()` is still awaiting `reads`: `watchContainer` delivers `blocksDeleted`.
    await made.backend.course.deleteUnit(made.courseId, gone.id);
    await settle();
    units.answer(staleSnapshot);
    await loading;

    expect(ids(store)).toEqual([keep.id]);
    expect(workspace.containers.some((c) => c.id === made.courseId)).toBe(true);
    expect([store.joinsOnWrite, store.canEdit]).toEqual([false, false]);
  });

  it('clears speculative openUnit when initial speculative #fetchBody fails with 404, 403, or 500', async () => {
    const made = await openCourse('private');
    const valid = await made.add('Valid Unit');

    for (const status of [404, 403, 500] as const) {
      const units = holdNext(vi.spyOn(made.backend.course, 'units'));
      vi.spyOn(made.backend.course, 'unit').mockRejectedValueOnce(
        new BackendError(status, { detail: `err-${status}` }),
      );
      const store = storeOf(made.workspace, made.courseId);
      const loading = store.load({ unitId: `speculative-${status}` });
      expect(store.openUnit?.unitId).toBe(`speculative-${status}`);
      await vi.waitFor(() => {
        expect(store.openUnit).toBeUndefined();
      });
      expect(made.workspace.problems).toEqual([]);

      units.answer([valid]);
      await loading;
      expect(store.status).toBe('ready');
      expect(store.openUnit).toBeUndefined();
      store.close();
    }
  });

  it('drops units deleted on the server while access was revoked, restoring 1/1 (100%) progress on reload', async () => {
    const made = await openCourse('private');
    const u1 = await made.add('Unit 1');
    const u2 = await made.add('Unit 2');
    const { store } = await forOther(made, 'joined');
    await store.load();
    expect(await store.toggleUnitComplete(u1.id)).toBe(true);
    expect(progress(store)).toEqual([1, 2, 50]);

    // Revoke access -> `containerDeleted` marks `missing === true` while `store.units` still holds `[u1, u2]`.
    await made.backend.removeMember(made.courseId, made.other.userId);
    await settle();
    expect(store.missing).toBe(true);

    // Delete `u2` on the server while `other` has no access.
    await made.backend.course.deleteUnit(made.courseId, u2.id);

    // Re-invite `other` and trigger `container` update -> `store.load()` reloads over existing `store.units`.
    await made.backend.addMember(made.courseId, made.other.userId, 'editor');
    await made.backend.patchContainer(made.courseId, { title: 'Onboarding Reloaded' });
    await vi.waitFor(() => {
      expect([store.status, store.missing]).toEqual(['ready', false]);
    });
    expect(ids(store)).toEqual([u1.id]);
    expect(progress(store)).toEqual([1, 1, 100]);
  });

  it.each([
    ['load() reloads', (store: CourseStore) => store.load()],
    [
      'join() reloads',
      async (store: CourseStore) => {
        expect(await store.join()).toBe(true);
      },
    ],
  ])('marks an open ready unit removed by others when it is gone after %s', async (_, again) => {
    const made = await openCourse('open');
    const remaining = await made.add('Remaining Unit');
    const doomed = await made.add('Deleted Meanwhile');
    const { store } = await forOther(made, 'not joined');
    await store.load();
    const shown = await openedUnit(store, doomed.id);
    expect(shown?.status).toBe('ready');

    // `doomed` is deleted on the backend without a live `blocksDeleted` message before the reading.
    vi.spyOn(made.other.course, 'units').mockResolvedValueOnce([remaining]);
    await again(store);
    expect(ids(store)).toEqual([remaining.id]);
    expect(store.openUnit).toBe(shown);
    expect(shown?.missing).toBe(true);
    expect(shown?.removed).toEqual({ by: 'others', title: 'Deleted Meanwhile' });
  });

  it('keeps initial body and status ready when unitChanged arrives during initial load and follow-up re-read fails with 500', async () => {
    const made = await openCourse('private');
    await made.backend.addMember(made.courseId, made.other.userId, 'editor');
    const unit = await made.add('Lesson 1');
    await made.backend.course.patchUnit(made.courseId, unit.id, {
      body: text('Initial Body'),
      readAt: unit.updatedAt,
    });
    const initialDetail = await made.backend.course.unit(made.courseId, unit.id);
    const read = vi.spyOn(made.backend.course, 'unit');
    const first = holdNext(read);
    read.mockRejectedValueOnce(new BackendError(500, { detail: 'transient' }));

    const shown = made.store.showUnit(unit.id);
    if (!shown) throw new Error('expected open unit');
    expect(shown.status).toBe('loading');

    // Live summary update arrives while initial `#fetchBody('first')` is still loading.
    await theyWrite(made, unit.id, 'Newer Body');
    await settle();
    expect(shown.status).toBe('loading');

    // Initial read resolves with the older snapshot; `#catchUp` triggers `#rereadBody`, which fails with 500.
    first.answer(initialDetail);
    await settle();
    expect(read).toHaveBeenCalledTimes(2);
    expect(shown.status).toBe('ready');
    expect(shown.body).toEqual(text('Initial Body'));
    expect(made.workspace.problems).toEqual([]);
  });

  it('keeps newer demoted permissions when members or workspaceRole updates race with load() or each other', async () => {
    const made = await openCourse('private');
    const { store } = await forOther(made, 'joined');

    // 1. Demotion during an in-flight `load()` must not be overwritten by `load()`'s older permissions.
    const units = holdNext(vi.spyOn(made.other.course, 'units'));
    const loading = store.load();
    await settle();
    await roleOfOther(made, 'viewer');
    await settle();
    expect(store.permissions.canEdit).toBe(false);

    units.answer([]);
    await loading;
    expect(store.status).toBe('ready');
    expect([store.permissions.canEdit, store.canEdit]).toEqual([false, false]);

    // 2. Two overlapping `refreshPermissions()` calls resolving out of order keep the newer one.
    const permissions = vi.spyOn(made.other, 'myPermissions');
    const [first, second] = [holdNext(permissions), holdNext(permissions)];
    await roleOfOther(made, 'editor');
    await roleOfOther(made, 'viewer');
    await settle();

    second.answer({ ...READ_ONLY_PERMISSIONS, canEdit: false });
    await settle();
    expect(store.permissions.canEdit).toBe(false);
    first.answer({ ...READ_ONLY_PERMISSIONS, canEdit: true, canComment: true });
    await settle();
    expect([store.permissions.canEdit, store.canEdit]).toEqual([false, false]);
  });

  it('preserves a unit created while load() reloads over an already-populated store', async () => {
    const { store, backend, courseId } = await openCourse('private');
    const existing = await store.createUnit({ kind: 'unit', title: 'Existing Unit' });
    const staleSnapshot = await backend.course.units(courseId);
    const units = holdNext(vi.spyOn(backend.course, 'units'));
    const reloading = store.load();
    await settle();

    const during = await store.createUnit({ kind: 'unit', title: 'Created During Load' });
    if (!existing || !during) throw new Error('expected created units');
    units.answer(staleSnapshot);
    await reloading;
    expect(ids(store)).toEqual([existing.id, during.id]);
  });

  it('has canEdit === true the moment status becomes ready when members WS refreshPermissions() resolves after units() during join()', async () => {
    const made = await openCourse('open');
    await made.store.setMinimumRole('editor');
    const unit = await made.add('Lesson 1');
    const { store } = await forOther(made, 'not joined');

    // Hold the WS `members` frame from `joinContainer` so it arrives while `reload()` (`load()`) is in flight,
    // matching the live server where HTTP 200 on POST /join beats the WebSocket broadcast by a few milliseconds.
    let holdsMembers = false;
    let deliverMembers: (() => void) | undefined;
    const realWatch = made.other.watchContainer.bind(made.other);
    vi.spyOn(made.other, 'watchContainer').mockImplementation((id, onChange) =>
      realWatch(id, (change) => {
        if (!holdsMembers || change.kind !== 'members') {
          onChange(change);
          return;
        }
        holdsMembers = false;
        deliverMembers = () => {
          onChange(change);
        };
      }),
    );
    await store.load({ unitId: unit.id });
    expect(entry(store)).toEqual({ status: 'ready', joinable: true, canEdit: false });
    holdsMembers = true;

    const unitsSnapshot = await made.other.course.units(made.courseId);
    const units = holdNext(vi.spyOn(made.other.course, 'units'));
    const latest = made.other.myPermissions.bind(made.other);
    // Call #1 is `refreshPermissions()` from the WS `members` event (`load()` reads permissions from `container()`).
    const permissions = vi.spyOn(made.other, 'myPermissions');
    const refreshed = holdNext(permissions);

    const seen = entriesOf(store);
    // Also capture state synchronously at the exact line `CourseStore.load()` sets `this.status = 'ready'`.
    let atReady: ReturnType<typeof entry> | undefined;
    const realRefreshAll = store.events.refreshAll.bind(store.events);
    vi.spyOn(store.events, 'refreshAll').mockImplementation(() => {
      atReady = entry(store);
      return realRefreshAll();
    });

    const joining = store.join();
    await settle();
    expect(store.status).toBe('loading');

    // Deliver the WS `members` event while `load()` is in flight; `refreshPermissions()` starts call #1.
    if (!deliverMembers) throw new Error('expected held members change');
    deliverMembers();
    await settle();
    expect(permissions).toHaveBeenCalledTimes(1);

    // `units()` finishes BEFORE `refreshPermissions()` resolves: `load()` applies its own fresh `canEdit: true`
    // (`permSeq > appliedSeq`) and waits for pending `refreshPermissions()` before exposing `status === 'ready'`.
    units.answer(unitsSnapshot);
    await settle();
    expect(store.permissions.canEdit).toBe(true);
    expect(store.status).toBe('loading');

    refreshed.answer(await latest(made.courseId));
    expect(await joining).toBe(true);
    flushSync();

    const ready = { status: 'ready', canEdit: true, joinable: false };
    expect(atReady).toEqual(ready);
    const readySeen = seen.filter(({ status }) => status === 'ready');
    expect(readySeen.length).toBeGreaterThan(0);
    for (const one of readySeen) expect(one).toEqual(ready);
    expect(entry(store)).toEqual(ready);
    expect(store.joining).toBe(false);
  });

  it('keeps joinable true when a members WS event arrives before joinContainer() resolves, until reload() transitions status', async () => {
    const made = await openCourse('open');
    await made.store.setMinimumRole('editor');
    const unit = await made.add('Lesson 1');
    const { store } = await forOther(made, 'not joined');
    await store.load({ unitId: unit.id });
    expect(entry(store)).toEqual({ status: 'ready', joinable: true, canEdit: false });

    // Simulate WS `members` broadcast arriving before HTTP 200 of `POST /join` resolves.
    const realJoin = made.other.joinContainer.bind(made.other);
    const joinHttp = held<ContainerMember>();
    let joinedMember: ContainerMember | undefined;
    vi.spyOn(made.other, 'joinContainer').mockImplementation(async (id) => {
      joinedMember = await realJoin(id);
      return joinHttp.promise;
    });
    const unitsSnapshot = await made.other.course.units(made.courseId);
    const units = holdNext(vi.spyOn(made.other.course, 'units'));
    const seen = entriesOf(store);

    const joining = store.join();
    await settle();
    // WS `members` already set `role === 'editor'`, yet `joinContainer()` has not resolved:
    // `joinable` must stay `true` while `status === 'ready'` so `course-join` does not unmount over read-only `<h1>`.
    expect([store.role, store.status]).toEqual(['editor', 'ready']);
    expect([store.joining, store.joinable]).toEqual([true, true]);

    // Resolve `joinContainer()` HTTP 200 -> `reload()` transitions `status` to `'loading'` and `joinable` to `false`.
    if (!joinedMember) throw new Error('expected pending join HTTP');
    joinHttp.answer(joinedMember);
    await settle();
    expect([store.status, store.joining, store.joinable]).toEqual(['loading', true, false]);

    // Finish `reload()` -> transitions directly to `status === 'ready'` with `joinable === false` and `canEdit === true`.
    units.answer(unitsSnapshot);
    expect(await joining).toBe(true);
    flushSync();
    expect(entry(store)).toEqual({ status: 'ready', joinable: false, canEdit: true });
    expect(store.joining).toBe(false);

    // Never exposed `status === 'ready'` with `joinable === false` while `canEdit === false`,
    // and never bounced `joinable` back to `true` after `status === 'loading'`.
    const sawLoading = seen.findIndex(({ status }) => status === 'loading');
    expect(sawLoading).toBeGreaterThanOrEqual(0);
    for (const before of seen.slice(0, sawLoading)) {
      if (before.status === 'ready') expect(before.joinable).toBe(true);
    }
    for (const after of seen.slice(sawLoading)) {
      expect(after.joinable).toBe(false);
      if (after.status === 'ready') expect(after.canEdit).toBe(true);
    }
  });

  it('invalidates an in-flight load() when a private course receives containerDeleted', async () => {
    const made = await openCourse('private');
    const unit = await made.add('Secret Lesson');
    const { store } = await forOther(made, 'joined');
    await store.load();
    expect(store.course?.visibility).toBe('private');

    const staleUnits = await made.other.course.units(made.courseId);
    const units = holdNext(vi.spyOn(made.other.course, 'units'));
    const reloading = store.load({ unitId: unit.id });
    expect(store.isSpeculativeUnit(unit.id)).toBe(true);
    await settle();

    // Delete the private course while `reloading` is still awaiting its units.
    await made.backend.deleteContainer(made.courseId);
    await settle();
    const isGone = (): void => {
      expect([store.missing, store.status, store.openUnit]).toEqual([true, 'failed', undefined]);
    };
    isGone();
    expect(store.isSpeculativeUnit(unit.id)).toBe(false);

    units.answer(staleUnits);
    await reloading;
    await settle();
    isGone();
  });

  it('re-reads once instead of treating a stale initial 404 as terminal when live unitChanged arrived during loading (bounded to one retry)', async () => {
    const made = await openCourse('private');
    await made.backend.addMember(made.courseId, made.other.userId, 'editor');
    const unit = await made.add('Restored Lesson');
    const notFound = (detail: string) => new BackendError(404, { detail });

    // 1. Stale initial 404 resolves after live `unitChanged` queued `#news`: recovers to `'ready'`.
    const unitSpy = vi.spyOn(made.backend.course, 'unit');
    const initial = holdNext(unitSpy);
    const shown = made.store.showUnit(unit.id);
    if (!shown) throw new Error('expected open unit');
    expect(shown.status).toBe('loading');

    // Live update/restoration broadcast arrives while initial `#fetchBody('first')` is still in flight.
    await theyWrite(made, unit.id, 'Restored Body');
    await settle();
    expect(shown.status).toBe('loading');
    initial.refuse(notFound('not found before restore'));
    await settle();
    expect(unitSpy).toHaveBeenCalledTimes(2);
    expect([shown.missing, shown.status]).toEqual([false, 'ready']);
    expect(shown.body).toEqual(text('Restored Body'));

    // 2. Bounded against infinite retry: if both `'first'` and `'retry'` fail with 404 despite `#news`, stops after 1 retry.
    const second = await made.add('Repeatedly Failing Lesson');
    unitSpy.mockClear();
    const [attempt1, attempt2] = [holdNext(unitSpy), holdNext(unitSpy)];
    const bounded = made.store.showUnit(second.id);
    if (!bounded) throw new Error('expected second open unit');
    bounded.unitChanged({ ...second, updatedAt: second.updatedAt + 1_000 });
    attempt1.refuse(notFound('attempt 1'));
    await settle();
    expect(unitSpy).toHaveBeenCalledTimes(2);
    expect(bounded.status).toBe('loading');

    // Queue another `#news` during `'retry'` and reject `'retry'` too -> must NOT issue a 3rd call.
    bounded.unitChanged({ ...second, updatedAt: second.updatedAt + 2_000 });
    attempt2.refuse(notFound('attempt 2'));
    await settle();
    expect(unitSpy).toHaveBeenCalledTimes(2);
    expect([bounded.missing, bounded.status]).toEqual([true, 'failed']);
  });
});

describe('a course loading while the permissions of its reader change', () => {
  /** A load under way, its units held, and the next `refreshes` of the permissions held too. */
  async function loadingOver(refreshes: number, before: 'never loaded' | 'loaded') {
    const made = await openCourse('private');
    const { store } = await forOther(made, 'joined');
    if (before === 'loaded') {
      await store.load();
      expect(store.canEdit).toBe(true);
    }
    const units = holdNext(vi.spyOn(made.other.course, 'units'));
    const permissions = vi.spyOn(made.other, 'myPermissions');
    const asked = Array.from({ length: refreshes }, () =>
      holdNext<ContainerPermissions>(permissions),
    );
    const loading = store.load();
    await settle();
    return { made, store, units, permissions, asked, loading };
  }
  const isReadOnly = (store: CourseStore): void => {
    expect(store.status).toBe('ready');
    expect(store.permissions).toEqual(READ_ONLY_PERMISSIONS);
    expect(store.canEdit).toBe(false);
  };
  const unavailable = new BackendError(500, { detail: 'permissions unavailable' });

  it('settles without waiting on a stale older refresh once a newer one applied', async () => {
    // The first refresh is held, the second answers by itself.
    const { made, store, units, asked, permissions, loading } = await loadingOver(
      1,
      'never loaded',
    );
    await roleOfOther(made, 'viewer');
    await roleOfOther(made, 'editor');
    await settle();
    expect(permissions).toHaveBeenCalledTimes(2);

    units.answer([]);
    await loading;
    expect([store.status, store.canEdit]).toEqual(['ready', true]);
    asked[0]?.answer({ ...READ_ONLY_PERMISSIONS, canEdit: false });
    await settle();
    expect(store.canEdit).toBe(true);
  });

  it('falls back to read-only when the refresh of a demotion fails, not to what it read before', async () => {
    const { made, store, units, asked, permissions, loading } = await loadingOver(1, 'loaded');
    await roleOfOther(made, 'viewer');
    await settle();
    expect(permissions).toHaveBeenCalledTimes(1);
    units.answer([]);
    await settle();
    expect(store.status).toBe('loading');
    asked[0]?.refuse(unavailable);
    await loading;
    isReadOnly(store);
  });

  it('is not kept loading by a stalled older refresh once the newer one failed, nor opened by it later', async () => {
    const { made, store, units, asked, permissions, loading } = await loadingOver(2, 'loaded');
    await roleOfOther(made, 'commenter');
    await roleOfOther(made, 'viewer');
    await settle();
    expect(permissions).toHaveBeenCalledTimes(2);
    units.answer([]);
    await settle();
    expect(store.status).toBe('loading');
    asked[1]?.refuse(unavailable);
    await loading;
    isReadOnly(store);

    // Even when the stalled one resolves with `canEdit: true`, `#failedSeq` rejects it.
    asked[0]?.answer({ ...READ_ONLY_PERMISSIONS, canEdit: true, canComment: true });
    await settle();
    isReadOnly(store);
  });
});
