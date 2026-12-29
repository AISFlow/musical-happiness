/**
 * The schedule of a course as a tab (`CourseScheduleTab`), the plan taken along from it, the
 * lectures of today given another day, many lectures made at once, and the pace that a
 * browser keeps for one account.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import BulkLectureDialog from '$lib/features/course/BulkLectureDialog.svelte';
import {
  plannerCalendar,
  plannerMarkdown,
  type Planner,
} from '$lib/features/course/course-schedule-export.ts';
import CourseScheduleTab from '$lib/features/course/CourseScheduleTab.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { addDays, calendarDate } from '$lib/logic/dates.ts';
import { AS_RECORDED, examDays, lecturePaceKey } from '$lib/logic/lecture-pacing.ts';
import { BackendError, isOwnSpace } from '$lib/state/backend.ts';
import type { ScheduledUnit } from '$lib/state/course-types.ts';
import { CourseStore } from '$lib/state/course.svelte.ts';
import { LearningTodayStore } from '$lib/state/learning-today.svelte.ts';

import { coursePath, courseRoute } from '../../../src/app/course-route.ts';
import { forgetUser } from '../../../src/app/last-workspace.ts';
import { parseRoute } from '../../../src/app/route-path.ts';
import { setup, settle } from '../../state/support.ts';

const TODAY = calendarDate(2026, 12, 30);
const day = (offset: number): string => addDays(TODAY, offset);

const stores: CourseStore[] = [];

beforeEach(async () => {
  localStorage.clear();
  await setLocale('ko', { reload: false });
});

afterEach(async () => {
  cleanup();
  for (const store of stores.splice(0)) store.close();
  vi.restoreAllMocks();
  await setLocale('en', { reload: false });
});

const LECTURES = [
  { title: '01강 극한', amount: 58, scheduledDate: day(-2) },
  { title: '02강 연속', amount: 75, scheduledDate: day(0) },
  { title: '03강 미분', amount: 42, scheduledDate: day(5) },
  { title: '04강 적분', amount: 55 },
];

/** A course of four lectures in a chapter, the reader's own, and its store as `by` opens it. */
async function openCourse(own = false, by: 'reader' | 'visitor' = 'reader') {
  const made = setup(undefined, () => 'ko');
  made.world.useClock(() => Date.UTC(2026, 11, 30, 12));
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

async function openTab(...how: Parameters<typeof openCourse>) {
  const made = await openCourse(...how);
  const onOpenUnit = vi.fn<(unitId: string) => void>();
  render(CourseScheduleTab, {
    props: { course: made.store, unitHref: (id) => `#${id}`, onOpenUnit, onBulkAdd: vi.fn() },
  });
  return { ...made, onOpenUnit };
}

/** What is drawn: each day with its lectures. */
const drawn = (): string[] =>
  screen.queryAllByTestId('plan-day').map((one) => {
    const titles = within(one).queryAllByTestId('plan-lecture-title');
    return [one.dataset.date, ...titles.map((title) => title.textContent.trim())].join(' ');
  });
const row = (title: string): HTMLElement => {
  const found = screen
    .getAllByTestId('plan-lecture')
    .find((one) => within(one).queryByText(title) !== null);
  if (!found) throw new Error(`no lecture ${title}`);
  return found;
};

describe('the schedule tab', () => {
  it('lists the lectures by day, those without one last, and leaves in what is asked for', async () => {
    const { onOpenUnit, store } = await openTab();
    const all = [
      '2026-12-28 01강 극한',
      '2026-12-30 02강 연속',
      '2027-01-04 03강 미분',
      ' 04강 적분',
    ];
    expect(drawn()).toEqual(all);
    expect(screen.getAllByRole('heading', { level: 3 })[0]).toHaveTextContent('2026-12-28 (월)');
    for (const [filter, at] of [
      ['overdue', 0],
      ['today', 1],
      ['upcoming', 2],
      ['unscheduled', 3],
    ] as const) {
      await fireEvent.click(screen.getByTestId(`plan-filter-${filter}`));
      expect(drawn()).toEqual([all[at]]);
    }
    const opened = within(row('04강 적분')).getByTestId('plan-lecture-title');
    await fireEvent.click(opened);
    expect(onOpenUnit).toHaveBeenCalledExactlyOnceWith(
      store.units.find((unit) => unit.title === '04강 적분')?.id,
    );
  });

  it('tells the time left at a pace, which is kept for the course', async () => {
    const { store, workspace } = await openTab();
    expect(screen.getByTestId('plan-runtime')).toHaveTextContent('3시간 50분');
    await fireEvent.change(screen.getByTestId('lecture-speed'), { target: { value: '1.4' } });
    await fireEvent.change(screen.getByTestId('lecture-buffer'), { target: { value: '15' } });
    // ceil(230 / 1.4) + 4 × 15
    expect(screen.getByTestId('plan-runtime')).toHaveTextContent('3시간 45분');
    expect(new CourseStore(workspace, store.courseId).lecturePace).toEqual({
      speed: 1.4,
      bufferMin: 15,
    });
    expect(new CourseStore(workspace, 'another').lecturePace).toEqual(AS_RECORDED);
  });

  it('ticks a lecture off, and gives it a day of the reader’s own that leaves the shared one', async () => {
    const { store } = await openTab();
    await fireEvent.click(within(row('01강 극한')).getByTestId('plan-to-today'));
    await waitFor(() => {
      expect(drawn()[0]).toBe('2026-12-30 01강 극한 02강 연속');
    });
    const moved = store.schedule.view?.units.find((unit) => unit.title === '01강 극한');
    expect(moved).toMatchObject({ scheduledDate: day(-2), myPlannedDate: day(0), overdue: false });
    expect(within(row('01강 극한')).getByTestId('plan-lecture-date-kind')).toHaveTextContent(
      '개인',
    );
    await waitFor(() => {
      expect(screen.getByTestId('plan-told')).toHaveTextContent('2026-12-30');
    });

    await fireEvent.click(within(row('01강 극한')).getByTestId('plan-clear-date'));
    await waitFor(() => {
      expect(drawn()[0]).toBe('2026-12-28 01강 극한');
    });
    await fireEvent.click(within(row('02강 연속')).getByTestId('plan-lecture-complete'));
    await waitFor(() => {
      expect(row('02강 연속')).toHaveAttribute('data-completed', 'true');
    });
    await fireEvent.click(screen.getByTestId('plan-show-completed'));
    expect(drawn()).not.toContain('2026-12-30 02강 연속');
  });

  it('puts a day back that the server does not take', async () => {
    const { backend } = await openTab();
    backend.course.failNext('putUnitSchedule', new BackendError(400, { detail: 'plannedDate' }));
    const input = within(row('04강 적분')).getByTestId<HTMLInputElement>('plan-my-date');
    await fireEvent.change(input, { target: { value: day(3) } });
    expect(await within(row('04강 적분')).findByRole('alert')).not.toHaveTextContent('plannedDate');
    expect(input).toHaveValue('');
    expect(drawn().at(-1)).toBe(' 04강 적분');
  });

  it('offers nothing to change to a reader who has not joined', async () => {
    await openTab(false, 'visitor');
    expect(drawn()).toHaveLength(4);
    for (const id of ['plan-lecture-complete', 'plan-to-today', 'plan-my-date', 'plan-bulk-add']) {
      expect(screen.queryByTestId(id)).toBeNull();
    }
  });

  it('calls no date shared in a space of one’s own', async () => {
    const { store } = await openTab(true);
    expect(drawn()).toHaveLength(4);
    expect(screen.queryByTestId('plan-lecture-date-kind')).toBeNull();
    expect(store.scheduledCount).toBe(3);
  });
});

describe('the plan taken along', () => {
  const lecture = (unitId: string, title: string, some: Partial<ScheduledUnit>): ScheduledUnit =>
    ({
      ...{ unitId, title, parentId: 'ch', completed: false, overdue: false },
      ...{ amount: 42, amountUnit: 'minutes', effectiveDate: day(0) },
      ...some,
    }) as ScheduledUnit;
  const long = '아주 긴 제목의 강의 '.repeat(8).trim();
  const planner: Planner = {
    title: '수학, I',
    locale: 'ko',
    today: TODAY,
    pace: { speed: 1.4, bufferMin: 0 },
    units: [
      lecture('u1', '극한; *뜻*\r\nBEGIN:VEVENT', { completed: true }),
      lecture('u2', long, { effectiveDate: day(1), amount: 20, amountUnit: 'problems' }),
      lecture('u3', '날짜 없음', { effectiveDate: null, amount: null, amountUnit: null }),
    ],
    exams: examDays([{ id: 'e', title: '6월 모의평가', examDate: day(1) }], TODAY),
    chapterOf: () => '1단원, 함수',
  };

  it('is a calendar of whole days that any client reads', () => {
    const file = plannerCalendar(planner, (id) => `https://fvoci.test/${id}`, 0);
    expect(file.replaceAll('\r\n', '')).not.toMatch(/[\r\n]/);
    const lines = file.split('\r\n');
    const size = (line: string): number => new TextEncoder().encode(line).length;
    expect(Math.max(...lines.map(size))).toBeLessThanOrEqual(75);
    expect(file).not.toContain('\uFFFD');

    const whole = file.replaceAll('\r\n ', '').split('\r\n');
    const of = (name: string): string[] => whole.filter((line) => line.startsWith(name));
    expect(of('BEGIN:VEVENT')).toHaveLength(2);
    expect(of('UID')).toEqual(['UID:unit-u1@fvoci', 'UID:unit-u2@fvoci']);
    expect(of('DTSTART')).toEqual(['DTSTART;VALUE=DATE:20261230', 'DTSTART;VALUE=DATE:20261231']);
    expect(of('SUMMARY')[1]).toBe(`SUMMARY:${long}`);
    expect(of('SUMMARY')[0]).toMatch(/^SUMMARY:극한\\; /);
    expect(of('DESCRIPTION')[0]).toMatch(
      /^DESCRIPTION:수학\\, I\\n.*1단원\\, 함수\\n.*42분.*1\.4x.*30분/,
    );
    expect(of('DESCRIPTION')[1]).toMatch(/20문제$/);
    expect(whole.at(-2)).toBe('END:VCALENDAR');
  });

  it('tells each event of its own lecture, in whatever order their days are', () => {
    const units = [
      lecture('late', '나중', { effectiveDate: day(9), amount: 90 }),
      lecture('none', '없음', { effectiveDate: null }),
      lecture('soon', '먼저', { effectiveDate: day(1), amount: 14 }),
    ];
    const chapterOf = ({ unitId }: ScheduledUnit): string => `장-${unitId}`;
    const file = plannerCalendar({ ...planner, units, chapterOf }, () => 'https://fvoci.test/', 0);
    const events = file.replaceAll('\r\n ', '').split('BEGIN:VEVENT').slice(1);
    expect(events).toEqual([
      expect.stringMatching(/UID:unit-late@[^]*SUMMARY:나중[^]*DESCRIPTION:.*장-late.*1시간 30분/),
      expect.stringMatching(/UID:unit-soon@[^]*SUMMARY:먼저[^]*DESCRIPTION:.*장-soon.*14분/),
    ]);
  });

  it('is a checklist by day as Markdown, its exams on theirs', () => {
    const text = plannerMarkdown(planner);
    expect(text).toMatch(/^# .*수학, I/);
    expect(text.split('\n').filter((line) => /^(## |- )/.test(line))).toEqual([
      '- **D-1** 6월 모의평가 · 2026-12-31 (목)',
      expect.stringMatching(/^## 2026-12-30 \(수\) · .*42분.*30분/),
      expect.stringMatching(/^- \[x\] 1단원, 함수 \/ 극한; .* · 42분.*30분.*$/),
      expect.stringMatching(/^## 2026-12-31 \(목\)/),
      '- **D-1** 6월 모의평가',
      expect.stringMatching(/^- \[ \] 1단원, 함수 \/ 아주 긴.* · 20문제$/),
      expect.stringMatching(/^## 미배정/),
      '- [ ] 1단원, 함수 / 날짜 없음',
    ]);
    expect(text).not.toMatch(/\n\n\n/);
  });
});

describe('a lecture of today given another day', () => {
  async function openToday() {
    const made = await openCourse();
    const today = new LearningTodayStore(made.workspace);
    await today.load(made.spaceId);
    const titles = () =>
      [today.overdueUnits, today.todayUnits].map((all) => all.map((u) => u.title));
    expect(titles()).toEqual([['01강 극한'], ['02강 연속']]);
    const [late] = today.overdueUnits;
    if (!late) throw new Error('nothing is overdue');
    return { ...made, today, titles, late };
  }

  it('is among today’s once pulled to today, and gone for a later one', async () => {
    const { today, titles, late, spaceId } = await openToday();
    expect(await today.rescheduleUnit(late, 0, spaceId)).toBe(true);
    expect(titles()).toEqual([[], ['02강 연속', '01강 극한']]);
    expect(today.todayUnits.at(-1)).toMatchObject({ myPlannedDate: TODAY, effectiveDate: TODAY });
    expect(await today.rescheduleUnit(late, 3, spaceId)).toBe(true);
    expect(titles()).toEqual([[], ['02강 연속']]);
    await today.load(spaceId);
    expect(titles()).toEqual([[], ['02강 연속']]);
  });

  it('stays where it was when that fails, and is written once for two presses', async () => {
    const { today, titles, late, spaceId, backend, workspace } = await openToday();
    const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
    backend.course.failNext('putUnitSchedule', new BackendError(503));
    expect(await today.rescheduleUnit(late, 1, spaceId)).toBe(false);
    expect(titles()[0]).toEqual(['01강 극한']);
    expect(report).toHaveBeenCalledOnce();
    const twice = [today.rescheduleUnit(late, 1, spaceId), today.rescheduleUnit(late, 7, spaceId)];
    expect(await Promise.all(twice)).toEqual([true, false]);
  });
});

it('keeps what a batch of lectures that stopped has left, and goes on from there', async () => {
  const { store } = await openCourse();
  const create = store.createUnit.bind(store);
  let made = 0;
  vi.spyOn(store, 'createUnit').mockImplementation((draft) =>
    (made += 1) === 3 ? Promise.resolve(undefined) : create(draft),
  );
  render(BulkLectureDialog, { props: { open: true, course: store } });
  const list = '2장. 수열\n1강 등차 50분\n2강 등비 40분\n3강 합 30분';
  await fireEvent.input(await screen.findByTestId('bulk-syllabus'), { target: { value: list } });
  expect(screen.getByTestId('bulk-totals')).toHaveTextContent('장 1개 · 강의 3개 · 총 시간 2시간');
  await fireEvent.click(screen.getByTestId('bulk-submit'));
  await waitFor(() => {
    expect(screen.getAllByTestId('bulk-item')).toHaveLength(2);
  });
  expect(screen.getByTestId('bulk-status')).toHaveTextContent('2개를 추가하고 멈췄습니다');

  await fireEvent.click(screen.getByTestId('bulk-submit'));
  await waitFor(() => {
    expect(store.units.map((unit) => unit.title)).toContain('3강 합');
  });
  const chapter = store.units.find((unit) => unit.title === '2장. 수열');
  expect(
    store.units
      .filter((unit) => unit.parentId === chapter?.id)
      .map(({ title, amount, amountUnit }) => `${title} ${amount} ${amountUnit}`),
  ).toEqual(['1강 등차 50 minutes', '2강 등비 40 minutes', '3강 합 30 minutes']);
});

it('has an address, and forgets the pace of a deleted account alone', () => {
  const route = { kind: 'course', workspaceId: 'w', courseId: 'c', courseTab: 'schedule' };
  expect(parseRoute('/w/w/courses/c', '', '?tab=schedule')).toEqual(route);
  expect(coursePath(courseRoute('w', 'c', route), '')).toBe('/w/w/courses/c?tab=schedule');
  const [mine, today, theirs] = [
    lecturePaceKey('me', 'c'),
    lecturePaceKey('me', 'today'),
    lecturePaceKey('me0', 'c'),
  ];
  for (const key of [mine, today, theirs]) localStorage.setItem(key, '{}');
  forgetUser('me');
  expect([mine, today, theirs].map((key) => localStorage.getItem(key))).toEqual([null, null, '{}']);
});
