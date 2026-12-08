/**
 * Store-level regression tests for `RoutinesStore`: per-routine serialization of
 * multi-day writes and patches without streak-delta loss, omitted-note PUT
 * semantics, midnight rollover detection, and `create()` recovery when the
 * initial list load failed.
 */
import { describe, expect, it, vi } from 'vitest';

import { RoutinesStore } from '$lib/features/routines/routines.svelte.ts';
import { addDays } from '$lib/logic/routine-days.ts';
import type {
  PutRoutineLogRequest,
  RoutineList,
  RoutinesApi,
  RoutineView,
} from '$lib/state/routine-types.ts';

import { setup } from './support.ts';

const TODAY = '2026-12-08';
const YESTERDAY = '2026-12-07';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flush(): Promise<void> {
  for (let i = 0; i < 6; i += 1) await Promise.resolve();
}

function sampleRoutine(over: Partial<RoutineView> = {}): RoutineView {
  return {
    id: 'r1',
    workspaceId: 'ws1',
    title: 'Run',
    icon: '🏃',
    color: 'green',
    kind: 'check',
    unit: '',
    targetValue: 1,
    targetDaysPerWeek: 2,
    sortOrder: 0,
    createdAt: 1,
    updatedAt: 1,
    canEdit: true,
    logs: [],
    todayLog: null,
    currentWeeklyStreak: 0,
    bestWeeklyStreak: 0,
    thisWeekDone: 0,
    team: { participants: 0, checkedInToday: 0 },
    ...over,
  };
}

function sampleList(routines: RoutineView[], today = TODAY): RoutineList {
  return {
    today,
    weekStart: '2026-12-07',
    from: addDays(today, -364),
    to: today,
    shared: true,
    routines,
  };
}

function mockApi(over: Partial<RoutinesApi> = {}): RoutinesApi {
  return {
    list: vi.fn(async () => sampleList([sampleRoutine()])),
    today: vi.fn(async () => ({ today: TODAY, routines: [] })),
    create: vi.fn(async () => sampleRoutine({ id: 'created' })),
    patch: vi.fn(async () => sampleRoutine()),
    remove: vi.fn(async () => undefined),
    putLog: vi.fn(async () => sampleRoutine()),
    deleteLog: vi.fn(async () => sampleRoutine()),
    participants: vi.fn(async () => ({
      today: TODAY,
      from: addDays(TODAY, -29),
      participants: [],
    })),
    ...over,
  };
}

async function withMockRoutines(api: RoutinesApi) {
  const made = setup();
  await made.workspace.load();
  vi.spyOn(made.backend, 'routines').mockResolvedValue(api);
  return made;
}

describe('RoutinesStore concurrency, note omission, create recovery, and rollover', () => {
  it('serializes writes to different days of one routine and keeps streak deltas intact', async () => {
    const first = deferred<RoutineView>();
    const second = deferred<RoutineView>();
    const calls: string[] = [];
    const base = sampleRoutine({ id: 'r1', targetDaysPerWeek: 2 });
    const api = mockApi({
      list: vi.fn(async () => sampleList([base])),
      putLog: vi.fn<RoutinesApi['putLog']>((_ws, _id, date) => {
        calls.push(date);
        return date === YESTERDAY ? first.promise : second.promise;
      }),
    });
    const made = await withMockRoutines(api);
    const store = new RoutinesStore(made.workspace, made.world.workspace.id);
    await store.load();

    const p1 = store.setDay('r1', YESTERDAY, 1);
    const p2 = store.setDay('r1', TODAY, 1);
    await flush();
    expect(calls).toEqual([YESTERDAY]);

    // Resolve first write while second is still pending: streak delta must stay 1, thisWeekDone 2.
    first.resolve(
      sampleRoutine({
        ...base,
        logs: [{ date: YESTERDAY, value: 1, note: 'server note' }],
        todayLog: null,
        thisWeekDone: 1,
        currentWeeklyStreak: 0,
        team: { participants: 1, checkedInToday: 0 },
      }),
    );
    await p1;
    await flush();
    expect(calls).toEqual([YESTERDAY, TODAY]);
    expect(store.routine('r1')?.todayLog?.value).toBe(1);
    expect(store.routine('r1')?.thisWeekDone).toBe(2);
    expect(store.routine('r1')?.currentWeeklyStreak).toBe(1);

    second.resolve(
      sampleRoutine({
        ...base,
        logs: [{ date: TODAY, value: 1, note: '' }],
        todayLog: { date: TODAY, value: 1, note: '' },
        thisWeekDone: 2,
        currentWeeklyStreak: 1,
        bestWeeklyStreak: 1,
        team: { participants: 1, checkedInToday: 1 },
      }),
    );
    await p2;
    expect(store.routine('r1')?.todayLog?.value).toBe(1);
    expect(store.routine('r1')?.thisWeekDone).toBe(2);
    expect(store.routine('r1')?.currentWeeklyStreak).toBe(1);
    expect(store.routine('r1')?.team?.checkedInToday).toBe(1);
    store.dispose();
  });

  it('omits note from PUT when undefined and triggers reload when server today rolled over', async () => {
    const bodies: PutRoutineLogRequest[] = [];
    const sleep = sampleRoutine({
      id: 'sleep',
      kind: 'metric',
      targetValue: 7,
      targetDaysPerWeek: 1,
    });
    let listCalls = 0;
    const api = mockApi({
      list: vi.fn(async () => {
        listCalls += 1;
        return sampleList([sleep], listCalls === 1 ? TODAY : '2026-12-09');
      }),
      putLog: vi.fn<RoutinesApi['putLog']>(async (_ws, _id, date, body) => {
        bodies.push(body);
        return sampleRoutine({
          ...sleep,
          logs: [{ date, value: body.value, note: body.note ?? 'kept on server' }],
          todayLog: null, // Server already crossed midnight to 2026-12-09.
        });
      }),
    });
    const made = await withMockRoutines(api);
    const store = new RoutinesStore(made.workspace, made.world.workspace.id);
    await store.load();

    await store.setDay('sleep', TODAY, 7);
    await flush();
    expect(bodies[0]).toEqual({ value: 7 });
    expect('note' in (bodies[0] ?? {})).toBe(false);
    expect(store.list?.today).toBe('2026-12-09');
    store.dispose();
  });

  it('loads the list after create() succeeds when initial load had failed', async () => {
    let failOnce = true;
    const created = sampleRoutine({ id: 'fresh', title: 'Read' });
    const api = mockApi({
      list: vi.fn(async () => {
        if (failOnce) {
          failOnce = false;
          throw new Error('offline');
        }
        return sampleList([created]);
      }),
      create: vi.fn(async () => created),
    });
    const made = await withMockRoutines(api);
    const store = new RoutinesStore(made.workspace, made.world.workspace.id);
    await store.load();
    expect(store.status).toBe('failed');
    expect(store.list).toBeUndefined();

    await store.create({ title: 'Read', kind: 'check' });
    await flush();
    expect(store.status).toBe('ready');
    expect(store.routine('fresh')?.title).toBe('Read');
    store.dispose();
  });

  it('serializes patch() with in-flight setDay() so neither overwrites the other', async () => {
    const patchGate = deferred<RoutineView>();
    const dayGate = deferred<RoutineView>();
    const order: string[] = [];
    const base = sampleRoutine({ id: 'r1', title: 'Old', targetDaysPerWeek: 1 });
    const api = mockApi({
      list: vi.fn(async () => sampleList([base])),
      patch: vi.fn(() => {
        order.push('patch');
        return patchGate.promise;
      }),
      putLog: vi.fn(() => {
        order.push('putLog');
        return dayGate.promise;
      }),
    });
    const made = await withMockRoutines(api);
    const store = new RoutinesStore(made.workspace, made.world.workspace.id);
    await store.load();

    const pPatch = store.patch('r1', { title: 'Renamed' });
    const pDay = store.setDay('r1', TODAY, 1);
    await flush();
    expect(order).toEqual(['patch']);

    patchGate.resolve(sampleRoutine({ ...base, title: 'Renamed' }));
    await pPatch;
    expect(store.routine('r1')?.title).toBe('Renamed');
    expect(store.routine('r1')?.todayLog?.value).toBe(1);
    expect(store.routine('r1')?.thisWeekDone).toBe(1);

    dayGate.resolve(
      sampleRoutine({
        ...base,
        title: 'Renamed',
        logs: [{ date: TODAY, value: 1, note: '' }],
        todayLog: { date: TODAY, value: 1, note: '' },
        thisWeekDone: 1,
        currentWeeklyStreak: 1,
        bestWeeklyStreak: 1,
      }),
    );
    await pDay;
    expect(order).toEqual(['patch', 'putLog']);
    expect(store.routine('r1')?.title).toBe('Renamed');
    expect(store.routine('r1')?.todayLog?.value).toBe(1);
    store.dispose();
  });

  it('preserves undefined baseline across queued taps on an originally unlogged day', async () => {
    const d1 = deferred<RoutineView>();
    const d2 = deferred<RoutineView>();
    const d3 = deferred<RoutineView>();
    const base = sampleRoutine({
      id: 'r1',
      kind: 'metric',
      targetValue: 0.5,
      targetDaysPerWeek: 2,
    });
    const put = vi
      .fn<RoutinesApi['putLog']>()
      .mockReturnValueOnce(d1.promise)
      .mockReturnValueOnce(d2.promise)
      .mockReturnValueOnce(d3.promise);
    const api = mockApi({ list: vi.fn(async () => sampleList([base])), putLog: put });
    const made = await withMockRoutines(api);
    const store = new RoutinesStore(made.workspace, made.world.workspace.id);
    await store.load();

    const p1 = store.setDay('r1', YESTERDAY, 0.5);
    const p2 = store.setDay('r1', TODAY, 0.5);
    const p3 = store.setDay('r1', TODAY, 1.0);
    await flush();

    d1.resolve(
      sampleRoutine({
        ...base,
        logs: [{ date: YESTERDAY, value: 0.5, note: '' }],
        thisWeekDone: 1,
        currentWeeklyStreak: 0,
      }),
    );
    await p1;
    expect(store.routine('r1')?.currentWeeklyStreak).toBe(1);

    // Tap 2 succeeds with 0.5, then Tap 3 fails: rollback must keep confirmed 0.5, not undefined.
    d2.resolve(
      sampleRoutine({
        ...base,
        logs: [
          { date: YESTERDAY, value: 0.5, note: '' },
          { date: TODAY, value: 0.5, note: '' },
        ],
        todayLog: { date: TODAY, value: 0.5, note: '' },
        thisWeekDone: 2,
        currentWeeklyStreak: 1,
      }),
    );
    await p2;
    (api.list as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error('offline'));
    d3.reject(new Error('offline'));
    await p3;
    expect(store.routine('r1')?.todayLog?.value).toBe(0.5);
    store.dispose();
  });

  it('rolls back check-then-uncheck failure on unlogged habit to unchecked and skips stale load', async () => {
    const base = sampleRoutine({ id: 'r1', targetDaysPerWeek: 1 });
    const staleList = deferred<RoutineList>();
    const listFn = vi
      .fn<RoutinesApi['list']>()
      .mockResolvedValueOnce(sampleList([base]))
      .mockReturnValueOnce(staleList.promise)
      .mockRejectedValue(new Error('offline'));
    const put1 = deferred<RoutineView>();
    const del2 = deferred<RoutineView>();
    const api = mockApi({
      list: listFn,
      putLog: vi.fn<RoutinesApi['putLog']>().mockReturnValueOnce(put1.promise),
      deleteLog: vi.fn<RoutinesApi['deleteLog']>().mockReturnValueOnce(del2.promise),
    });
    const made = await withMockRoutines(api);
    const store = new RoutinesStore(made.workspace, made.world.workspace.id);
    await store.load();

    // Offline check -> uncheck failure must keep todayLog null (not stuck checked).
    const p1 = store.setDay('r1', TODAY, 1);
    const p2 = store.setDay('r1', TODAY, 0);
    await flush();
    put1.reject(new Error('offline'));
    del2.reject(new Error('offline'));
    await Promise.all([p1, p2]);
    expect(store.routine('r1')?.todayLog).toBeNull();

    // A stale load started before a settled write must not overwrite the settled write.
    const confirmed = sampleRoutine({
      ...base,
      logs: [{ date: TODAY, value: 1, note: '' }],
      todayLog: { date: TODAY, value: 1, note: '' },
      thisWeekDone: 1,
      currentWeeklyStreak: 1,
    });
    (api.putLog as ReturnType<typeof vi.fn>).mockResolvedValueOnce(confirmed);
    const pLoad = store.load();
    await store.setDay('r1', TODAY, 1);
    staleList.resolve(sampleList([base]));
    await pLoad;
    await flush();
    expect(store.routine('r1')?.todayLog?.value).toBe(1);
    store.dispose();
  });

  it('drains queued rollover and failed setDay reload across trailing writes', async () => {
    const base = sampleRoutine({ id: 'r1', targetDaysPerWeek: 1 });
    const listFn = vi.fn<RoutinesApi['list']>(async () => sampleList([base]));
    const d1 = deferred<RoutineView>();
    const d2 = deferred<RoutineView>();
    const api = mockApi({
      list: listFn,
      putLog: vi
        .fn<RoutinesApi['putLog']>()
        .mockReturnValueOnce(d1.promise)
        .mockReturnValueOnce(d2.promise)
        .mockRejectedValueOnce(new Error('fail')),
      patch: vi.fn<RoutinesApi['patch']>().mockRejectedValueOnce(new Error('patch fail')),
    });
    const made = await withMockRoutines(api);
    const store = new RoutinesStore(made.workspace, made.world.workspace.id);
    await store.load();

    // Rollover detected on write 1 even when write 2 is queued behind it.
    const w1 = store.setDay('r1', TODAY, 1);
    const w2 = store.setDay('r1', YESTERDAY, 1);
    await flush();
    d1.resolve(
      sampleRoutine({ ...base, logs: [{ date: TODAY, value: 1, note: '' }], todayLog: null }),
    );
    d2.resolve(
      sampleRoutine({ ...base, logs: [{ date: YESTERDAY, value: 1, note: '' }], todayLog: null }),
    );
    await Promise.all([w1, w2]);
    await flush();
    expect(listFn).toHaveBeenCalledTimes(2);

    // Failed trailing patch drains deferred reload from earlier failed setDay.
    const w3 = store.setDay('r1', TODAY, 1);
    const pPatch = store.patch('r1', { title: 'New' }).catch(() => 'caught');
    await Promise.all([w3, pPatch]);
    await flush();
    expect(listFn).toHaveBeenCalledTimes(3);
    store.dispose();
  });
});
