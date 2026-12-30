/**
 * One day for all that is told of today where the setting follows the device (`auto`): the zone
 * it is reckoned in is followed as the device travels (`state/schedule-day.svelte.ts`), and the
 * backend in memory has the day of the device for every list and copy, as the server does. And
 * what that day makes of a course template: its lectures are on study days, whatever weekday it
 * is copied on (`state/memory/copies.ts`).
 */
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { todayUnitOf } from '$lib/api/course-schedules.ts';
import { studyDaysIncludes } from '$lib/logic/course-schedule.ts';
import { parseCalendarDate, type CalendarDate } from '$lib/logic/dates.ts';
import { LearningTodayStore } from '$lib/state/learning-today.svelte.ts';
import { scheduleTimeZone } from '$lib/state/schedule-day.svelte.ts';

import { browserTravelsTo, loadTemplates, setup } from './support.ts';
import { watched } from './watched.svelte.ts';

const dateOf = (text: string | null | undefined): CalendarDate => {
  const date = parseCalendarDate(text ?? '');
  if (!date) throw new Error(`no date: ${text}`);
  return date;
};

/** The backend of a reader in Seoul, on whose clock it is `instant`. */
async function inSeoul(instant: number) {
  vi.setSystemTime(instant);
  const made = setup(await loadTemplates());
  made.world.useClock(() => Date.now());
  await made.workspace.load();
  await made.workspace.changeSettings({ timeZone: 'auto' });
  const ws = made.world.workspace.id;
  const copyOf = async (key: string) => {
    const templates = await made.backend.templates(ws);
    const template = templates.find((one) => one.properties.templateKey === key);
    const { id } = await made.backend.duplicateContainer(template?.id ?? '', false, ws);
    return { id, ...(await made.backend.course.schedule(id)) };
  };
  return { ...made, ws, copyOf, courses: made.backend.course };
}

beforeEach(() => {
  browserTravelsTo('Asia/Seoul');
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('is reckoned in another zone once the device is in one, for what shows it', () => {
  const { workspace } = setup();
  const seen: string[] = [];
  const stop = watched(() => seen.push(scheduleTimeZone(workspace)));
  browserTravelsTo('America/Lima');
  window.dispatchEvent(new Event('focus'));
  flushSync();
  expect(seen).toEqual(['Asia/Seoul', 'America/Lima']);
  stop();
});

it.each([
  ['the last second of the 10th', Date.UTC(2026, 10, 10, 14, 59, 59), '2026-11-10'],
  ['midnight, the 10th in UTC still', Date.UTC(2026, 10, 10, 15), '2026-11-11'],
])('is one day at %s in Seoul, for each list and each copy', async (_name, instant, today) => {
  const { backend, courses, ws, copyOf } = await inSeoul(instant);
  const { id } = await courses.createCourse(ws, { title: 'A', visibility: 'private' });
  const unit = await courses.createUnit(id, { title: 'U', scheduledDate: today });
  await courses.reviews.scheduleUnitReview(id, unit.id, { scheduledDate: today });
  const [hub, workspace, learning, reviews, copy, routines] = [
    await backend.accountToday(),
    await backend.workspaceToday(ws),
    await courses.learningToday(ws),
    await courses.reviews.getWorkspaceTodayReviews(ws),
    await copyOf('csat-lecture-planner'),
    await (await backend.routines()).today(ws),
  ];
  const days = [hub, workspace, learning, copy, routines].map((told) => told.today);
  expect([...days, copy.schedule?.startDate]).toEqual([...days, today].map(() => today));
  expect(hub.units.map((one) => one.title)).toContain('U');
  expect(reviews.map(({ unitTitle, overdueDays }) => [unitTitle, overdueDays])).toEqual([['U', 0]]);
});

describe('a course template', () => {
  it.each([0, 1, 2, 3, 4, 5, 6])('keeps its days off, copied %i days on', async (days) => {
    // From Thursday 2026-12-31 to the Wednesday after, a Sunday among them.
    const { copyOf } = await inSeoul(Date.UTC(2026, 11, 31 + days, 3));
    for (const key of ['course-study-plan', 'csat-lecture-planner']) {
      const { schedule, units, today } = await copyOf(key);
      if (!schedule) throw new Error('no example schedule');
      const dates = units.map((unit) => dateOf(unit.scheduledDate));
      expect(schedule.startDate).toBe(today);
      expect(dates.filter((date) => !studyDaysIncludes(schedule.studyDays, date))).toEqual([]);
      // One a day, in the order of the outline, up to the target date.
      expect(dates).toEqual([...new Set(dates)].sort());
      expect([schedule.targetDate, dates.at(-1) ?? ''].sort().at(-1)).toBe(schedule.targetDate);
    }
  });

  it('puts a lecture off a Sunday, and the ones right after it out of its way', async () => {
    const { copyOf } = await inSeoul(Date.UTC(2027, 0, 3, 3));
    const { units } = await copyOf('csat-lecture-planner');
    // The days the server gives them (`container_copy/tests.rs`): Monday on, the Friday free.
    const first = ['2027-01-04', '2027-01-05', '2027-01-06', '2027-01-07', '2027-01-09'];
    expect(units.slice(0, 5).map((unit) => unit.scheduledDate)).toEqual(first);
  });

  it('is left as it is where it is somebody’s own, a lecture on a day off as well', async () => {
    const { backend, courses, ws } = await inSeoul(Date.UTC(2027, 0, 3, 3));
    const { id } = await courses.createCourse(ws, { title: 'A', visibility: 'private' });
    await courses.createUnit(id, { title: 'U', scheduledDate: '2026-12-06' });
    const period = { startDate: '2026-12-01', targetDate: '2026-12-05', studyDays: 31 };
    await courses.putSchedule(id, period);
    const { id: made } = await backend.duplicateContainer(id, false, ws);
    const { schedule, units } = await courses.schedule(made);
    expect([schedule, units[0]?.scheduledDate]).toMatchObject([period, '2026-12-06']);
  });
});

it('has where a lecture was paused by now, once it is pulled to today', async () => {
  const { workspace, courses, ws } = await inSeoul(Date.UTC(2027, 0, 3, 3));
  const { id } = await courses.createCourse(ws, { title: 'A', visibility: 'private' });
  const unit = await courses.createUnit(id, { title: 'U', scheduledDate: '2027-01-02' });
  const today = new LearningTodayStore(workspace);
  await today.load(ws);
  const [late] = today.overdueUnits;
  if (!late) throw new Error('nothing is overdue');
  // Watched on in another tab, after this one read its list.
  await courses.putUnitProgress(id, unit.id, { lastPosition: '24:15' });
  await today.rescheduleUnit(late, 0, ws);
  expect(today.todayUnits).toMatchObject([{ lastPosition: '24:15', myPlannedDate: '2027-01-03' }]);
  today.close();
});

it('says of the hub’s lecture that none was paused where the server says nothing of it', () => {
  const workspace = {
    ...{ workspaceId: 'w', workspaceName: 'W', orgId: 'o', orgName: 'O', isPersonal: false },
  };
  const unit = {
    ...{ courseId: 'c', courseTitle: 'A', unitId: 'u', parentId: '', title: 'U' },
    ...{ amount: null, amountUnit: null, scheduledDate: null, myPlannedDate: null },
    effectiveDate: '2027-01-03',
  };
  expect(todayUnitOf({ ...unit, workspace })).toEqual({ ...unit, lastPosition: null, workspace });
});
