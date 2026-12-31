/**
 * The week over a course's schedule (`ScheduleWeekStrip`), the time a redistribution cannot
 * tell, and the lectures of today put in the reader's plan of the day, from the schedule
 * (`CourseSectionPanels`) and from the hub (`TodayHubLearningTab`), by `lecture-planner.ts`.
 */
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import ScheduleRedistributeSection from '$lib/features/course/ScheduleRedistributeSection.svelte';
import { DayPlan } from '$lib/features/today/day-plan.svelte.ts';
import { STUDY_DAYS_ALL } from '$lib/logic/course-schedule.ts';
import { calendarDate } from '$lib/logic/dates.ts';
import { CourseStore } from '$lib/state/course.svelte.ts';

import CourseSectionPanels from '../../../src/app/CourseSectionPanels.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import TodayHubLearningTab from '../../../src/app/TodayHubLearningTab.svelte';
import { settle } from '../../state/support.ts';

import { day, openCourse, passTo, TODAY, usePlannerCourse } from './planner-course.ts';

usePlannerCourse();

const scrolled = vi.fn();
beforeEach(() => {
  scrolled.mockClear();
  // jsdom lays nothing out, and has no scrolling to a part of the page.
  Element.prototype.scrollIntoView = scrolled;
});

type Opened = Awaited<ReturnType<typeof openCourse>>;

/** The schedule of the course as its page has it. */
async function openTab({ workspace, store }: Opened) {
  const router = new Router('');
  const links = { unitHref: () => '#', onOpenUnit: vi.fn(), onBulkAdd: vi.fn() };
  const at = { workspace, router, tab: 'schedule', focusMeetingId: undefined } as const;
  const shown = render(CourseSectionPanels, { props: { ...at, ...links, store } });
  await screen.findByTestId('course-schedule-tab');
  return { router, shown };
}

const drawn = (): (string | undefined)[] =>
  screen.queryAllByTestId('plan-day').map((one) => one.dataset.date);
const text = (one: HTMLElement): string => one.textContent.replace(/\s+/g, ' ').trim();

it('begins with nothing picked where another course is shown', async () => {
  const made = await openCourse();
  const { course } = made.backend;
  const { id } = await course.createCourse(made.spaceId, { title: 'B', visibility: 'open' });
  for (const title of ['1강', '2강']) await course.createUnit(id, { title });
  const second = new CourseStore(made.workspace, id);
  await second.load({ activeTab: 'schedule' });
  const { shown } = await openTab(made);
  await fireEvent.click(screen.getByTestId('plan-filter-overdue'));
  expect(drawn()).toEqual([day(-2)]);
  await shown.rerender({ store: second });
  expect(drawn()).toEqual(['']);
  // Nothing of it has a day: there is no week to show.
  expect(screen.queryByTestId('plan-week')).toBeNull();
  second.close();
});

describe('the week over the schedule', () => {
  it('tells each day from today, and goes to one the filter had left out', async () => {
    const made = await openCourse();
    const { store, backend } = made;
    await backend.course.exams.create(store.courseId, {
      ...{ title: '모의평가', examDate: day(3), maxScore: 100 },
    });
    // Without Saturday and Sunday, which are days 3 and 4 from today.
    const span = { startDate: day(-5), targetDate: day(30), studyDays: 0b0011111 };
    expect(await store.schedule.saveSchedule(span)).toMatchObject({ ok: true });
    store.setLecturePace({ speed: 1.5, bufferMin: 15 });
    await store.load({ activeTab: 'exams' });
    await openTab(made);
    await screen.findByTestId('plan-week-exam');
    expect(screen.getAllByTestId('plan-week-day').map(text)).toEqual([
      '2026-12-30 (수) 오늘 30 강의 1개 1시간 5분',
      '2026-12-31 (목) 목 31 강의 0개',
      '2027-01-01 (금) 금 1 강의 0개',
      '2027-01-02 (토) 토 2 쉬는 날 D-3 모의평가',
      '2027-01-03 (일) 일 3 쉬는 날',
      '2027-01-04 (월) 월 4 강의 1개 43분',
      '2027-01-05 (화) 화 5 강의 0개',
    ]);
    expect(within(screen.getByTestId('plan-week')).getAllByRole('button')).toHaveLength(3);

    await fireEvent.click(screen.getByTestId('plan-filter-overdue'));
    await fireEvent.click(screen.getByRole('button', { name: /^2027-01-04/ }));
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: '2027-01-04 (월)' })).toHaveFocus();
    });
    expect(scrolled.mock.contexts).toEqual([document.activeElement]);
    expect(drawn()).toContain(day(3));
  });
});

it('tells no time of the longest day where a lecture on it has none', async () => {
  const { store, backend, chapterId } = await openCourse();
  const lecture = { kind: 'unit', title: '05강', parentId: chapterId } as const;
  await backend.course.createUnit(store.courseId, { ...lecture, scheduledDate: day(0) });
  await store.schedule.refresh();
  const preview = { from: TODAY, target: day(0), studyDays: STUDY_DAYS_ALL };
  const rest = { fromError: undefined, busy: false, onMine: vi.fn(), onShared: vi.fn() };
  const props = { course: store, fromDate: TODAY, ...preview, ...rest };
  render(ScheduleRedistributeSection, { props });
  for (const id of ['redistribute-now-mine', 'redistribute-after-mine']) {
    expect(screen.getByTestId(id)).toHaveTextContent(/강 · 실소요 \u2014$/);
  }
});

describe('the lectures of today in the plan of the day', () => {
  const planOf = ({ workspace, spaceId }: Opened) =>
    new DayPlan({
      userId: workspace.me?.id ?? '',
      workspaceId: spaceId,
      date: calendarDate(2026, 12, 30),
    });
  const add = () => fireEvent.click(screen.getByTestId('plan-today-lectures'));
  const told = () => screen.getByTestId('plan-today-told');

  it('go in once each, at the pace, around what is planned, with the way there', async () => {
    const made = await openCourse();
    const { store, backend, chapterId } = made;
    const lecture = { kind: 'unit', title: '05강', parentId: chapterId } as const;
    await backend.course.createUnit(store.courseId, { ...lecture, scheduledDate: day(0) });
    await store.schedule.refresh();
    store.setLecturePace({ speed: 1.5, bufferMin: 15 });
    const { router } = await openTab(made);
    planOf(made).add({ kind: 'card', refId: 'c', durationMin: 30 }, () => 13 * 60);
    await add();
    expect(told()).toHaveTextContent('강의 2개를 하루 계획에 담았습니다.');
    // 75 minutes are 50 at the speed and 15 to go over them, from noon; no length counts as 45.
    const blocks = planOf(made).blocks.map((one) => [one.kind, one.startMin, one.durationMin]);
    expect(blocks).toEqual([
      ['unit', 12 * 60, 60],
      ['card', 13 * 60, 30],
      ['unit', 13 * 60 + 30, 45],
    ]);
    vi.setSystemTime(Date.UTC(2026, 11, 30, 16));
    await add();
    expect(told()).toHaveTextContent('오늘 강의는 모두 하루 계획에 있습니다.');
    expect(planOf(made).blocks.map((one) => one.startMin)).toEqual([720, 780, 810]);
    await fireEvent.click(screen.getByTestId('plan-today-open'));
    expect(router.route.kind).toBe('todayHub');
  });

  it('are said to have been left out where the day is over, or the browser keeps none', async () => {
    const made = await openCourse();
    await openTab(made);
    vi.setSystemTime(Date.UTC(2026, 11, 30, 22, 50));
    await add();
    expect(told()).toHaveTextContent('빈 시간이 모자라 1개는 담지 못했습니다.');
    expect(planOf(made).blocks).toEqual([]);
    passTo(0);
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    await add();
    expect(told()).toHaveTextContent('이 브라우저에 계획을 저장하지 못했습니다.');
  });

  it('go in from the hub, the overdue ones left where they are', async () => {
    const made = await openCourse();
    const { workspace, spaceId: workspaceId } = made;
    render(TodayHubLearningTab, { workspace, workspaceId, router: new Router('') });
    await screen.findByTestId('learning-overdue-item');
    await add();
    await settle();
    const lecture = made.store.units.find((unit) => unit.title === '02강 연속');
    expect(planOf(made).blocks).toEqual([
      { kind: 'unit', refId: lecture?.id, startMin: 12 * 60, durationMin: 75 },
    ]);
  });

  it.each(['reader who is not on the course', 'guest'])('are not offered to a %s', async (who) => {
    const made = await openCourse(false, who === 'guest' ? 'reader' : 'visitor');
    if (who === 'guest' && made.workspace.info) {
      made.workspace.info = { ...made.workspace.info, role: 'guest' };
    }
    expect(made.store.canTrackProgress).toBe(who === 'guest');
    await openTab(made);
    expect(screen.queryByTestId('plan-week')).not.toBeNull();
    expect(screen.queryByTestId('plan-today-lectures')).toBeNull();
  });
});
