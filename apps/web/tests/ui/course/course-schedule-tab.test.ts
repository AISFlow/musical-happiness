/**
 * The schedule of a course as a tab (`CourseScheduleTab`), the plan taken along from it, the
 * lectures of today given another day, writes and readings that cross, and the pace that a
 * browser keeps for one account.
 */
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';

import {
  lengthText,
  plannerCalendar,
  plannerMarkdown,
  type Planner,
} from '$lib/features/course/course-schedule-export.ts';
import CourseScheduleTab from '$lib/features/course/CourseScheduleTab.svelte';
import { AS_RECORDED, examDays, lecturePaceKey } from '$lib/logic/lecture-pacing.ts';
import { BackendError } from '$lib/state/backend.ts';
import type { ScheduledUnit } from '$lib/state/course-types.ts';
import { CourseStore } from '$lib/state/course.svelte.ts';
import { LearningTodayStore } from '$lib/state/learning-today.svelte.ts';

import CourseSectionPanels from '../../../src/app/CourseSectionPanels.svelte';
import { coursePath, courseRoute } from '../../../src/app/course-route.ts';
import { forgetUser } from '../../../src/app/last-workspace.ts';
import { parseRoute } from '../../../src/app/route-path.ts';
import { settle } from '../../state/support.ts';

import { day, openCourse, passTo, TODAY, usePlannerCourse } from './planner-course.ts';

usePlannerCourse();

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

  it('gives the day typed once it is entered or left, not one of each key', async () => {
    const { store } = await openTab();
    const write = vi.spyOn(store.schedule, 'setUnitPlannedDate');
    const field = () => within(row('04강 적분')).getByTestId<HTMLInputElement>('plan-my-date');
    const type = async (...values: string[]): Promise<void> => {
      for (const value of values) await fireEvent.input(field(), { target: { value } });
      await fireEvent.change(field());
    };
    // What a browser has of the keys 2027, 01, 12: a date at almost each of them.
    await type('0002-01-01', '0020-01-01', '2027-01-01', '2027-01-12');
    expect(write).not.toHaveBeenCalled();
    // The schedule read again meanwhile leaves what is typed.
    await store.schedule.refresh();
    expect(field()).toHaveValue('2027-01-12');
    await fireEvent.keyDown(field(), { key: 'Enter' });
    await waitFor(() => {
      expect(drawn()).toContain('2027-01-12 04강 적분');
    });
    expect(write.mock.calls.map(([, date]) => date)).toEqual(['2027-01-12']);

    await type('2027-01-01', '2027-01-15');
    await fireEvent.blur(field());
    await waitFor(() => {
      expect(drawn()).toContain('2027-01-15 04강 적분');
    });
    // Emptied, it is put back: a day is taken away by its button. Left as it was, nothing is said.
    await type('');
    await fireEvent.blur(field());
    expect(field()).toHaveValue('2027-01-15');
    await fireEvent.blur(field());
    expect(write).toHaveBeenCalledTimes(2);

    await fireEvent.click(within(row('04강 적분')).getByTestId('plan-clear-date'));
    await waitFor(() => {
      expect(screen.getByTestId('plan-told')).toHaveTextContent('04강 적분: 날짜 없음');
    });
  });

  it('puts a day back that the server does not take', async () => {
    const { backend } = await openTab();
    backend.course.failNext('putUnitSchedule', new BackendError(400, { detail: 'plannedDate' }));
    const input = within(row('04강 적분')).getByTestId<HTMLInputElement>('plan-my-date');
    input.focus();
    await fireEvent.input(input, { target: { value: day(3) } });
    await fireEvent.keyDown(input, { key: 'Enter' });
    expect(await within(row('04강 적분')).findByRole('alert')).not.toHaveTextContent('plannedDate');
    expect(input).toHaveValue('');
    expect(drawn().at(-1)).toBe(' 04강 적분');
  });

  it('counts from the day it is by now, not the one it was drawn on', async () => {
    const { store } = await openTab();
    expect(store.schedule.today).toBe(TODAY);
    passTo(1);
    await fireEvent.click(within(row('01강 극한')).getByTestId('plan-to-today'));
    await waitFor(() => {
      expect(drawn()).toContain(`${day(1)} 01강 극한`);
    });
    expect(store.schedule.today).toBe(day(1));
    passTo(2);
    await fireEvent.click(within(row('04강 적분')).getByTestId('plan-next-day'));
    await waitFor(() => {
      expect(drawn()).toContain(`${day(3)} 04강 적분`);
    });
  });

  it('offers nothing to change to a reader who has not joined', async () => {
    await openTab(false, 'visitor');
    expect(drawn()).toHaveLength(4);
    for (const id of ['plan-lecture-complete', 'plan-to-today', 'plan-my-date', 'plan-bulk-add']) {
      expect(screen.queryByTestId(id)).toBeNull();
    }
  });

  it('shows today’s exams, and leaves out no day of an exam alone past the lectures drawn', async () => {
    const { store } = await openTab();
    const units = store.schedule.view?.units ?? [];
    const [first] = units;
    if (!first || !store.schedule.view) throw new Error('no lecture');
    const many = Array.from({ length: 100 }, (_, at) => ({
      ...{ ...first, unitId: `m${at}`, title: `${at}`, overdue: false },
      ...{ scheduledDate: day(1), effectiveDate: day(1) },
    }));
    store.schedule.take({ ...store.schedule.view, units: many });
    const exam = { courseId: store.courseId, examDate: day(9), location: '', scope: '' };
    store.events.exams = [
      { ...exam, id: 'far', title: '수능' },
      { ...exam, id: 'now', title: '쪽지 시험', examDate: day(0) },
    ] as unknown as typeof store.events.exams;
    await settle();
    expect(screen.getAllByTestId('plan-lecture')).toHaveLength(99);
    expect(screen.queryAllByTestId('plan-day-exam')).toHaveLength(1);
    await fireEvent.click(screen.getByTestId('plan-more'));
    expect(screen.getAllByTestId('plan-lecture')).toHaveLength(100);
    expect(screen.getAllByTestId('plan-day-exam').at(-1)).toHaveTextContent('수능');
    expect(screen.queryByTestId('plan-more')).toBeNull();
    await fireEvent.click(screen.getByTestId('plan-filter-today'));
    expect(screen.getAllByTestId('plan-day-exam').map((one) => one.textContent.trim())).toEqual([
      expect.stringContaining('쪽지 시험'),
    ]);
  });

  it('makes no calendar file of no date, and shows that the plan was copied', async () => {
    const { store, backend } = await openTab();
    const written: string[] = [];
    vi.stubGlobal('navigator', {
      clipboard: {
        writeText: (text: string) => {
          written.push(text);
          return Promise.resolve();
        },
      },
    });
    await fireEvent.click(screen.getByTestId('plan-copy-markdown'));
    await waitFor(() => {
      expect(screen.getByTestId('plan-copy-markdown')).toHaveTextContent('복사됨');
    });
    expect(written).toEqual([expect.stringContaining('01강 극한')]);
    vi.unstubAllGlobals();

    expect(screen.getByTestId('plan-export-ics')).toBeEnabled();
    const view = await backend.course.schedule(store.courseId);
    const units = view.units.map((unit) => ({
      ...unit,
      ...{ scheduledDate: null, effectiveDate: null, overdue: false },
    }));
    store.schedule.take({ ...view, units });
    await settle();
    expect(screen.getByTestId('plan-export-ics')).toBeDisabled();
    expect(screen.getByTestId('plan-export-ics')).toHaveAccessibleDescription(/날짜가 정해진 강의/);
  });

  it('begins with nothing picked where another course is shown', async () => {
    const { store: first, workspace, backend, spaceId } = await openCourse();
    const { id } = await backend.course.createCourse(spaceId, { title: 'B', visibility: 'open' });
    for (const title of ['1강', '2강']) await backend.course.createUnit(id, { title });
    const second = new CourseStore(workspace, id);
    await second.load({ activeTab: 'schedule' });
    const props = { workspace, tab: 'schedule', focusMeetingId: undefined } as const;
    const links = { unitHref: () => '#', onOpenUnit: vi.fn(), onBulkAdd: vi.fn() };
    const shown = render(CourseSectionPanels, { props: { ...props, ...links, store: first } });
    await fireEvent.click(await screen.findByTestId('plan-filter-overdue'));
    expect(drawn()).toHaveLength(1);
    await shown.rerender({ store: second });
    expect(drawn()).toEqual([' 1강 2강']);
    second.close();
  });

  it('names a button first by what is written on it', async () => {
    await openTab();
    const button = within(row('04강 적분')).getByTestId('plan-next-day');
    expect(button.getAttribute('aria-label')?.indexOf(button.textContent.trim())).toBe(0);
  });

  it('calls no date shared in a space of one’s own', async () => {
    const { store } = await openTab(true);
    expect(drawn()).toHaveLength(4);
    expect(screen.queryByTestId('plan-lecture-date-kind')).toBeNull();
    expect(store.schedule.scheduledUnitCount).toBe(3);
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
    // One whole day each, without an end: the day after 9999-12-31 is none.
    expect(of('DTEND')).toEqual([]);
    expect(of('TRANSP')).toHaveLength(2);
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

  it('says no length of a lecture that has none', () => {
    const lengths = [null, 0, 42].map((amount) =>
      lengthText(lecture('u', '', { amount }), AS_RECORDED),
    );
    expect(lengths).toEqual(['', '', '42분']);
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
    expect(await today.rescheduleUnit(late, 0, spaceId)).toBe(TODAY);
    expect(titles()).toEqual([[], ['02강 연속', '01강 극한']]);
    expect(today.todayUnits.at(-1)).toMatchObject({ myPlannedDate: TODAY, effectiveDate: TODAY });
    expect(await today.rescheduleUnit(late, 3, spaceId)).toBe(day(3));
    expect(titles()).toEqual([[], ['02강 연속']]);
    await today.load(spaceId);
    expect(titles()).toEqual([[], ['02강 연속']]);
  });

  it('stays where it was when that fails, and is written once for two presses', async () => {
    const { today, titles, late, spaceId, backend, workspace } = await openToday();
    const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
    backend.course.failNext('putUnitSchedule', new BackendError(503));
    expect(await today.rescheduleUnit(late, 1, spaceId)).toBeUndefined();
    expect(titles()[0]).toEqual(['01강 극한']);
    expect(report).toHaveBeenCalledOnce();
    const twice = [today.rescheduleUnit(late, 1, spaceId), today.rescheduleUnit(late, 7, spaceId)];
    expect(await Promise.all(twice)).toEqual([day(1), undefined]);
  });

  it('is given a day counted from the day it is by now', async () => {
    const { today, late, spaceId, store } = await openToday();
    passTo(1);
    expect(await today.rescheduleUnit(late, 0, spaceId)).toBe(day(1));
    expect(today.today).toBe(day(1));
    await store.schedule.refresh();
    expect(store.schedule.unit(late.unitId)?.myPlannedDate).toBe(day(1));
  });

  it('is read again behind the list, which stays where that fails', async () => {
    const { today, titles, spaceId, backend, workspace } = await openToday();
    const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
    backend.course.failNext('learningToday', new BackendError(503));
    await today.refresh(spaceId);
    expect([today.status, titles()]).toEqual(['ready', [['01강 극한'], ['02강 연속']]]);
    expect(report).not.toHaveBeenCalled();
    passTo(1);
    await today.refresh(spaceId);
    expect(titles()).toEqual([['01강 극한', '02강 연속'], []]);
  });
});

describe('writes and readings of a schedule that cross', () => {
  /** Holds the answer of the next `name` until the function returned is called. */
  function holdAnswer(courses: object, name: 'patchUnit' | 'schedule'): () => void {
    const real = (Reflect.get(courses, name) as (...args: unknown[]) => Promise<unknown>).bind(
      courses,
    );
    let release = (): void => undefined;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    vi.spyOn(courses as Record<typeof name, typeof real>, name).mockImplementationOnce(
      async (...args) => {
        const answer = await real(...args);
        await held;
        return answer;
      },
    );
    return release;
  }
  const dayOf = (store: CourseStore, unitId: string) =>
    store.schedule.unit(unitId)?.effectiveDate ?? null;

  it('keeps a redistribution over the later answer for one unit, and reads what is so', async () => {
    const { store, backend } = await openCourse();
    const last = store.schedule.view?.units.at(-1);
    if (!last) throw new Error('no lecture');
    const release = holdAnswer(backend.course, 'patchUnit');
    const moving = store.schedule.patchUnitMeta(last.unitId, { scheduledDate: day(30) });
    await settle();
    const dealt = { fromDate: day(0), targetDate: day(3), studyDays: 127 };
    expect((await store.schedule.redistributeShared(dealt)).ok).toBe(true);
    const after = dayOf(store, last.unitId);
    expect(after).toBe(day(3));

    const read = vi.spyOn(backend.course, 'schedule');
    release();
    expect((await moving).ok).toBe(true);
    expect(dayOf(store, last.unitId)).toBe(after);
    await settle();
    expect(read).toHaveBeenCalledOnce();
    expect(dayOf(store, last.unitId)).toBe(after);
  });

  it('reads once more what a write of the reader’s own came across', async () => {
    const { store, backend } = await openCourse();
    const [first, second] = store.schedule.view?.units ?? [];
    if (!first || !second) throw new Error('no lecture');
    const release = holdAnswer(backend.course, 'schedule');
    // Somebody else moves the second, and the reading that this brings is answered only after
    // a write to the first.
    await backend.course.patchUnit(store.courseId, second.unitId, { scheduledDate: day(8) });
    await settle();
    await store.schedule.setUnitPlannedDate(first.unitId, day(2));
    expect(dayOf(store, second.unitId)).toBe(day(0));
    release();
    await settle();
    expect([dayOf(store, first.unitId), dayOf(store, second.unitId)]).toEqual([day(2), day(8)]);
  });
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
