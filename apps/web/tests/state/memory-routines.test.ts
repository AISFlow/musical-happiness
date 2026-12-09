/**
 * The routines of the backend in memory (state/memory/routines.ts), as the
 * server answers them: one-tap days in the reader's 14-day window, a habit's
 * day 0 or 1, the streak and week, the team's counts in the shared workspace
 * and none in the own space, and who may change a routine.
 */
import { describe, expect, it } from 'vitest';

import { addDays } from '$lib/logic/routine-days.ts';
import { isBackendError } from '$lib/state/backend.ts';
import { ownSpaceOf } from '$lib/state/memory/spaces.ts';

import { setup } from './support.ts';

async function status(promise: Promise<unknown>): Promise<number> {
  try {
    await promise;
  } catch (error) {
    if (isBackendError(error)) return error.status;
    throw error;
  }
  return 200;
}

async function apis() {
  const made = setup();
  return { ...made, mine: await made.backend.routines(), theirs: await made.other.routines() };
}

describe('memory routines', () => {
  it('checks a day in one tap, counts the week and refuses days out of the window', async () => {
    const { world, mine } = await apis();
    const at = world.workspace.id;
    const run = await mine.create(at, { title: 'Run', kind: 'check', targetDaysPerWeek: 1 });
    const { today } = await mine.list(at);
    const checked = await mine.putLog(at, run.id, today, { value: 1, note: '5km' });
    expect([checked.thisWeekDone, checked.currentWeeklyStreak]).toEqual([1, 1]);
    expect(checked.team).toEqual({ participants: 1, checkedInToday: 1 });
    const keptNote = await mine.putLog(at, run.id, today, { value: 1 });
    expect(keptNote.todayLog?.note).toBe('5km');
    const clearedNote = await mine.putLog(at, run.id, today, { value: 1, note: '' });
    expect(clearedNote.todayLog?.note).toBe('');
    expect(await status(mine.putLog(at, run.id, today, { value: 2 }))).toBe(400);
    expect(await status(mine.putLog(at, run.id, addDays(today, 1), { value: 1 }))).toBe(400);
    expect(await status(mine.putLog(at, run.id, addDays(today, -14), { value: 1 }))).toBe(400);
    const strip = await mine.today(at);
    expect(strip.routines.map((one) => one.todayValue)).toEqual([1]);
    const unchecked = await mine.deleteLog(at, run.id, today);
    expect(unchecked.todayLog).toBeUndefined();
  });

  it('lets its maker change a routine and nobody else of the team', async () => {
    const { world, mine, theirs } = await apis();
    const at = world.workspace.id;
    const read = await mine.create(at, { title: 'Read', kind: 'check' });
    expect(await status(theirs.patch(at, read.id, { title: 'Mine now' }))).toBe(403);
    expect(await status(theirs.remove(at, read.id))).toBe(403);
    const changed = await mine.patch(at, read.id, { targetDaysPerWeek: 3 });
    expect(changed.targetDaysPerWeek).toBe(3);
    await mine.remove(at, read.id);
    expect((await mine.list(at)).routines).toEqual([]);
  });

  it('has no team in the own space', async () => {
    const { world, backend, mine } = await apis();
    const own = ownSpaceOf(world, backend.userId).id;
    const sleep = await mine.create(own, {
      title: 'Sleep',
      kind: 'metric',
      unit: 'h',
      targetValue: 7,
    });
    const list = await mine.list(own);
    expect(list.shared).toBe(false);
    expect(list.routines[0]?.team).toBeUndefined();
    expect(await status(mine.participants(own, sleep.id))).toBe(404);
  });

  it('allows multi-line notes, excludes future/archived team logs, and refuses archived participants', async () => {
    const { world, backend, mine } = await apis();
    const at = world.workspace.id;
    const run = await mine.create(at, { title: 'Run', kind: 'check', targetDaysPerWeek: 1 });
    const { today } = await mine.list(at);

    const multiline = await mine.putLog(at, run.id, today, { value: 1, note: 'line 1\nline 2' });
    expect(multiline.todayLog?.note).toBe('line 1\nline 2');
    expect(await status(mine.putLog(at, run.id, today, { value: 1, note: 'a\tb' }))).toBe(400);

    // Move clock back 1 day so the logged date is now in the future within the same week.
    world.now = () => Date.now() - 86_400_000;
    const shifted = await mine.list(at);
    const shiftedRun = shifted.routines.find((one) => one.id === run.id);
    expect(shiftedRun?.thisWeekDone).toBe(0);
    expect(shiftedRun?.currentWeeklyStreak).toBe(0);
    expect(shiftedRun?.team).toEqual({ participants: 0, checkedInToday: 0 });

    // Restore clock, archive routine, verify zero team counts and 404 participants.
    world.now = () => Date.now();
    await mine.patch(at, run.id, { archived: true });
    const afterArchive = await mine.list(at);
    expect(afterArchive.routines.find((one) => one.id === run.id)?.team).toEqual({
      participants: 0,
      checkedInToday: 0,
    });
    expect(await status(mine.participants(at, run.id))).toBe(404);
    expect(backend.userId).toBeTruthy();
  });
});
