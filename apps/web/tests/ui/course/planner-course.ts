/** The course the planner's tests are of: four lectures in a chapter, opened on a fixed day. */
import { cleanup } from '@testing-library/svelte';
import { afterEach, beforeEach, vi } from 'vitest';

import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { addDays, calendarDate } from '$lib/logic/dates.ts';
import { isOwnSpace } from '$lib/state/backend.ts';
import { CourseStore } from '$lib/state/course.svelte.ts';

import { browserTravelsTo, settle, setup } from '../../state/support.ts';

export const TODAY = calendarDate(2026, 12, 30);
export const day = (offset: number): string => addDays(TODAY, offset);
/** The clock of the server and of the device alike: noon, `days` after today. */
export const passTo = (days: number): void => {
  vi.setSystemTime(Date.UTC(2026, 11, 30 + days, 12));
};

const stores: CourseStore[] = [];

/**
 * Korean, an empty browser and the fixed day before each test, and none of it after. The day is
 * one of UTC: the browser is there, whose zone the reader's setting follows (`auto`).
 */
export function usePlannerCourse(): void {
  beforeEach(async () => {
    localStorage.clear();
    passTo(0);
    browserTravelsTo('UTC');
    await setLocale('ko', { reload: false });
  });
  afterEach(async () => {
    cleanup();
    for (const store of stores.splice(0)) store.close();
    vi.restoreAllMocks();
    vi.useRealTimers();
    await setLocale('en', { reload: false });
  });
}

const LECTURES = [
  { title: '01강 극한', amount: 58, scheduledDate: day(-2) },
  { title: '02강 연속', amount: 75, scheduledDate: day(0) },
  { title: '03강 미분', amount: 42, scheduledDate: day(5) },
  { title: '04강 적분', amount: 55 },
];

/** A course of four lectures in a chapter, the reader's own, and its store as `by` opens it. */
export async function openCourse(own = false, by: 'reader' | 'visitor' = 'reader') {
  const made = setup(undefined, () => 'ko');
  made.world.useClock(() => Date.now());
  await made.workspace.load();
  const space = made.workspace.workspaces.find((one) => isOwnSpace(one) === own);
  if (!space) throw new Error('the seed has no such space');
  await made.workspace.load(space.id);
  const { course: courses } = by === 'reader' ? made.backend : made.other;
  const course = await courses.createCourse(space.id, { title: '수학 I', visibility: 'open' });
  const chapter = await courses.createUnit(course.id, { kind: 'chapter', title: '1단원' });
  for (const lecture of LECTURES) {
    const minutes = { amountUnit: 'minutes', parentId: chapter.id } as const;
    await courses.createUnit(course.id, { kind: 'unit', ...lecture, ...minutes });
  }
  const store = new CourseStore(made.workspace, course.id);
  stores.push(store);
  await store.load({ activeTab: 'schedule' });
  await settle();
  return { ...made, store, spaceId: space.id, chapterId: chapter.id };
}
