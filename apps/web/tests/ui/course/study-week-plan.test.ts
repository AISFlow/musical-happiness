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
import { VIEW_READER } from '$lib/state/view-looks.ts';

import CourseSectionPanels from '../../../src/app/CourseSectionPanels.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import TodayHubLearningTab from '../../../src/app/TodayHubLearningTab.svelte';

import { settle } from '../../state/support.ts';
import { browserLocks } from '../today/support.ts';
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
/** What the week tells of its days, today first. */
const week = (): string[] => screen.getAllByTestId('plan-week-day').map(text);

/** Presses what leads to a day, and waits to be there. */
async function goTo(from: HTMLElement, heading: string): Promise<void> {
  await fireEvent.click(from);
  await waitFor(() => {
    expect(screen.getByRole('heading', { name: heading })).toHaveFocus();
  });
}

/** Adds lectures of no known length to a day of the course. */
async function addLectures({ store, backend, chapterId }: Opened, on: string, count = 1) {
  const lecture = { kind: 'unit', title: '05강', parentId: chapterId, scheduledDate: on } as const;
  for (let at = 0; at < count; at += 1) await backend.course.createUnit(store.courseId, lecture);
  await store.schedule.refresh();
}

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
  it('tells each day from today, and goes to one that is not shown', async () => {
    const made = await openCourse();
    const { store, backend } = made;
    const mock = { title: '모의평가', examDate: day(3), maxScore: 100 };
    await backend.course.exams.create(store.courseId, mock);
    // Without Saturday and Sunday, which are days 3 and 4 from today.
    const span = { startDate: day(-5), targetDate: day(30), studyDays: 0b0011111 };
    expect(await store.schedule.saveSchedule(span)).toMatchObject({ ok: true });
    store.setLecturePace({ speed: 1.5, bufferMin: 15 });
    await store.load({ activeTab: 'exams' });
    await openTab(made);
    const exam = await screen.findByTestId('plan-week-exam');
    expect(week()).toEqual([
      '오늘 30 강의 1개 1시간 5분 2026-12-30 (수)',
      '목 31 강의 0개 2026-12-31 (목)',
      '금 1 강의 0개 2027-01-01 (금)',
      '토 2 쉬는 날 D-3 모의평가 2027-01-02 (토)',
      '일 3 쉬는 날 2027-01-03 (일)',
      '월 4 강의 1개 43분 2027-01-04 (월)',
      '화 5 강의 0개 2027-01-05 (화)',
    ]);
    expect(document.querySelector('[aria-current="date"]')).toHaveTextContent('오늘 30');
    expect(within(screen.getByTestId('plan-week')).getAllByRole('button')).toHaveLength(3);

    await fireEvent.click(screen.getByTestId('plan-show-completed'));
    await fireEvent.click(screen.getByTestId('plan-filter-overdue'));
    await goTo(screen.getByRole('button', { name: /^월 4 .*2027-01-04/ }), '2027-01-04 (월)');
    expect(scrolled.mock.contexts).toEqual([document.activeElement]);
    expect(drawn()).toContain(day(3));
    // The filter alone had left the day out: the lectures done stay hidden.
    expect(screen.getByTestId('plan-show-completed')).not.toBeChecked();

    // An exam is led to where there is no lecture at all, whatever was picked while there were:
    // there is nothing to filter, and only the Markdown has exams to take along.
    await fireEvent.click(screen.getByTestId('plan-filter-overdue'));
    for (const { id, parentId } of store.units) {
      if (parentId === '') await backend.course.deleteUnit(store.courseId, id);
    }
    await store.schedule.refresh();
    expect(await screen.findByTestId('plan-no-units')).toBeInTheDocument();
    expect(drawn()).toEqual([day(3)]);
    for (const gone of ['filter-all', 'show-completed', 'export-ics', 'export-incomplete', 'empty'])
      expect(screen.queryByTestId(`plan-${gone}`)).toBeNull();
    for (const there of ['copy-markdown', 'download-markdown'])
      expect(screen.getByTestId(`plan-${there}`)).toBeEnabled();
    await goTo(exam, '2027-01-02 (토)');
  });

  it('goes past the rows drawn without drawing those before, and back to the first day', async () => {
    const made = await openCourse();
    await addLectures(made, day(-1), 100);
    await openTab(made);
    expect(drawn()).toEqual([day(-2), day(-1)]);
    await goTo(screen.getByRole('button', { name: /^오늘 30/ }), '2026-12-30 (수)');
    expect(drawn()).toEqual([day(0), day(5), '']);
    await goTo(screen.getByTestId('plan-earlier'), '2026-12-28 (월)');
    expect(drawn()).toEqual([day(-2), day(-1)]);
    expect(screen.queryByTestId('plan-earlier')).toBeNull();
  }, 15_000);
});

it('tells no time of the longest day where a lecture on it has none', async () => {
  const made = await openCourse();
  await addLectures(made, day(0));
  const preview = { from: TODAY, target: day(0), studyDays: STUDY_DAYS_ALL };
  const rest = { fromError: undefined, busy: false, onMine: vi.fn(), onShared: vi.fn() };
  const props = { course: made.store, fromDate: TODAY, ...preview, ...rest };
  render(ScheduleRedistributeSection, { props });
  for (const id of ['redistribute-now-mine', 'redistribute-after-mine']) {
    expect(screen.getByTestId(id)).toHaveTextContent(/강 · 실소요 \u2014$/);
  }
});

it('tells the time of some lectures as theirs alone, on the screen and in the note of it', async () => {
  const made = await openCourse();
  made.store.setLecturePace({ speed: 1.5, bufferMin: 15 });
  await openTab(made);
  expect(screen.queryByTestId('plan-untimed')).toBeNull();
  await addLectures(made, day(0));
  await addLectures(made, day(2));
  expect(text(await screen.findByTestId('plan-untimed'))).toBe(
    '시간이 적히지 않은 강의 2개는 시간 계산에서 뺐습니다.',
  );
  const loads = screen.getAllByTestId('plan-day-load').map(text);
  expect(loads.slice(1, 4)).toEqual([
    '강의 2개 · 그중 시간이 적힌 1개: 1시간 15분 (1.5x 실소요 1시간 5분)',
    '강의 1개',
    '강의 1개 · 42분 (1.5x 실소요 43분)',
  ]);
  const writeText = vi.fn((_note: string) => Promise.resolve());
  vi.stubGlobal('navigator', { clipboard: { writeText } });
  await fireEvent.click(screen.getByTestId('plan-copy-markdown'));
  vi.unstubAllGlobals();
  const headings = writeText.mock.lastCall?.[0].match(/(?<=^## .*)강의.*/gm);
  expect(headings).toEqual(loads);
});

describe('the lectures of today in the plan of the day', () => {
  const planOf = ({ workspace, spaceId }: Opened) =>
    new DayPlan({
      userId: workspace.me?.id ?? '',
      workspaceId: spaceId,
      date: calendarDate(2026, 12, 30),
    });
  const button = () => screen.getByTestId('plan-today-lectures');
  /** Presses the button, and waits for its turn to have come. */
  const add = async (): Promise<void> => {
    await fireEvent.click(button());
    await settle();
  };
  const told = () => screen.getByTestId('plan-today-told');
  const keyOf = ({ workspace, spaceId }: Opened): string =>
    `fvoci:day-plan:${workspace.me?.id ?? ''}:${spaceId}:${day(0)}`;
  const lectureOf = ({ store }: Opened, title: string): string => {
    const found = store.units.find((unit) => unit.title === title);
    if (!found) throw new Error(`no lecture ${title}`);
    return found.id;
  };
  const planned = (made: Opened) => planOf(made).blocks.map(({ refId }) => refId);

  it('go in once each, at the pace, around what is planned, with the way there', async () => {
    const made = await openCourse();
    await addLectures(made, day(0));
    made.store.setLecturePace({ speed: 1.5, bufferMin: 15 });
    const { router } = await openTab(made);
    expect(week()[0]).toBe('오늘 30 강의 2개 2026-12-30 (수)');
    // Another tab puts a card in as the lectures are given their times: right before the write.
    const card = { kind: 'card', refId: 'c', startMin: 13 * 60, durationMin: 30 };
    const read = localStorage.getItem.bind(localStorage);
    let looks = 0;
    const reading = vi.spyOn(Storage.prototype, 'getItem').mockImplementation((key) => {
      if (key === keyOf(made) && (looks += 1) === 2) {
        localStorage.setItem(key, JSON.stringify({ blocks: [card] }));
      }
      return read(key);
    });
    await add();
    reading.mockRestore();
    expect(looks).toBe(3);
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
    // The way there names the workspace: opened in a new tab, it is the same plan.
    const there = screen.getByTestId('plan-today-open');
    expect(there).toHaveAttribute('href', `/today?ws=${made.spaceId}`);
    await fireEvent.click(there);
    expect(router.route).toEqual({ kind: 'todayHub', workspaceId: made.spaceId });
    // What was said is not said of a lecture that has come since.
    await addLectures(made, day(0));
    await waitFor(() => {
      expect(text(told())).toBe('');
    });
  });

  it('stay out where the day is over, the browser keeps none, or a day is changing', async () => {
    const made = await openCourse();
    await openTab(made);
    vi.setSystemTime(Date.UTC(2026, 11, 30, 22, 50));
    await add();
    expect(told()).toHaveTextContent('자리가 모자라 강의 1개는 담지 못했습니다.');
    expect(planOf(made).blocks).toEqual([]);
    passTo(0);
    const write = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    await add();
    expect(text(told())).toBe('이 브라우저에 계획을 저장하지 못해 강의를 담지 못했습니다.');
    expect(screen.queryByTestId('plan-today-open')).toBeNull();
    // Once there is room, a press puts them in.
    write.mockRestore();
    await add();
    expect(told()).toHaveTextContent('강의 1개를 하루 계획에 담았습니다.');
    expect(planOf(made).blocks).toHaveLength(1);
    // Nothing is put in while the day of one is being changed: it may be today's no more.
    const lecture = made.store.units.find((unit) => unit.title === '02강 연속');
    const moved = made.store.schedule.setUnitPlannedDate(lecture?.id ?? '', day(1));
    await waitFor(() => {
      expect(screen.getByTestId('plan-today-lectures')).toBeDisabled();
    });
    expect(await moved).toMatchObject({ ok: true });
    await waitFor(() => {
      expect(screen.queryByTestId('plan-today-lectures')).toBeNull();
    });
  });

  /** Today's learning as the hub has it. */
  async function openHub({ workspace, spaceId: workspaceId }: Opened): Promise<void> {
    render(TodayHubLearningTab, { workspace, workspaceId, router: new Router('') });
    await screen.findByTestId('learning-overdue-item');
  }

  it('go in once from the hub while another tab is at the plan, however often it is pressed', async () => {
    const locks = browserLocks();
    const made = await openCourse();
    const letGo = await locks.hold(keyOf(made));
    await openHub(made);
    await add();
    await add();
    expect(button()).toHaveAttribute('aria-busy', 'true');
    // Not taken from under the keyboard while it waits.
    expect(button()).toBeEnabled();
    expect([text(told()), planOf(made).blocks]).toEqual(['', []]);
    await letGo();
    expect(told()).toHaveTextContent('강의 1개를 하루 계획에 담았습니다.');
    expect(button()).toHaveAttribute('aria-busy', 'false');
    expect(planOf(made).blocks).toHaveLength(1);
    expect(locks.request).toHaveBeenCalledTimes(2);
    // Pressed again, what was said is taken away: the same words would not be heard again.
    const letGoAgain = await locks.hold(keyOf(made));
    await add();
    expect(text(told())).toBe('');
    await letGoAgain();
    await settle();
    expect(told()).toHaveTextContent('오늘 강의는 모두 하루 계획에 있습니다.');
  });

  it('are those asked for, and told of while none has come since', async () => {
    const locks = browserLocks();
    const made = await openCourse();
    await openTab(made);
    const letGo = await locks.hold(keyOf(made));
    await add();
    await addLectures(made, day(0));
    await letGo();
    expect(button()).toHaveAttribute('aria-busy', 'false');
    expect(text(told())).toBe('');
    expect(planned(made)).toEqual([lectureOf(made, '02강 연속')]);
  });

  it.each([
    ['one of two is completed', 1, [750]],
    ['the only one is completed', 0, []],
    ['the page is left', 0, [750]],
  ])('go in as it is when their turn comes: %s', async (what, others, starts) => {
    const locks = browserLocks();
    const made = await openCourse();
    await addLectures(made, day(0), others);
    vi.setSystemTime(Date.UTC(2026, 11, 30, 12, 15, 59));
    const { shown } = await openTab(made);
    const letGo = await locks.hold(keyOf(made));
    await add();
    if (what === 'the page is left') shown.unmount();
    else await made.store.progress.toggleComplete(lectureOf(made, '02강 연속'));
    await settle();
    vi.setSystemTime(Date.UTC(2026, 11, 30, 12, 16, 1));
    await letGo();
    await settle();
    expect(planOf(made).blocks.map(({ startMin }) => startMin)).toEqual(starts);
    if (others > 0) expect(told()).toHaveTextContent('강의 1개를 하루 계획에 담았습니다.');
  });

  it('go in from the hub though another course is picked while they wait', async () => {
    const locks = browserLocks();
    const made = await openCourse();
    const { course } = made.backend;
    const { id } = await course.createCourse(made.spaceId, { title: 'B', visibility: 'open' });
    await course.createUnit(id, { kind: 'unit', title: 'B1', scheduledDate: day(0) });
    await openHub(made);
    /** The first chip is every course, and the last one the other. */
    const pick = (at: number) =>
      fireEvent.click(screen.getAllByTestId('learning-course-chip').at(at) ?? document);
    const pressThenPick = async (at: number): Promise<void> => {
      const letGo = await locks.hold(keyOf(made));
      await add();
      await pick(at);
      await letGo();
      await settle();
    };
    await pick(-1);
    const write = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    await pressThenPick(0);
    expect(told()).toHaveTextContent('이 브라우저에 계획을 저장하지 못해');
    write.mockRestore();
    await pressThenPick(-1);
    expect(planOf(made).blocks).toHaveLength(2);
    expect(told()).toHaveTextContent('강의 2개를 하루 계획에 담았습니다.');
  });

  it('stay out from the hub while one of them is being completed or given another day', async () => {
    const made = await openCourse();
    const { course } = made.backend;
    await addLectures(made, day(0));
    await openHub(made);
    const [, second, ...more] = screen.getAllByTestId('learning-today-item');
    if (!second || more.length > 0) throw new Error('two lectures are due today');
    for (const [method, press] of [
      ['putUnitProgress', 'learning-item-complete'],
      ['putUnitSchedule', 'learning-item-move-1'],
    ] as const) {
      let refuse: (error: Error) => void = () => undefined;
      const asked = new Promise<never>((_, reject) => {
        refuse = reject;
      });
      vi.spyOn(course, method).mockReturnValueOnce(asked);
      expect(button()).toBeEnabled();
      await fireEvent.click(within(second).getByTestId(press));
      expect(button()).toBeDisabled();
      refuse(new Error('offline'));
      await settle();
    }
    expect(button()).toBeEnabled();
  });

  it('go in from the hub, the overdue ones left where they are', async () => {
    const made = await openCourse();
    await openHub(made);
    await add();
    const lecture = made.store.units.find((unit) => unit.title === '02강 연속');
    expect(planOf(made).blocks).toEqual([
      { kind: 'unit', refId: lecture?.id, startMin: 12 * 60, durationMin: 75 },
    ]);
  });

  it.each([
    ['to a reader who is not on the course', 'visitor', {}],
    ['to a guest', 'reader', { info: { role: 'guest' } }],
    ['where the workspace is locked', 'reader', { info: { ssoRequired: true } }],
    ['from another workspace', 'reader', { info: { id: 'elsewhere' } }],
    ['of a template', 'reader', { course: { isTemplate: true } }],
    ['on another day than the schedule is of', 'reader', { days: 1 }],
  ] as const)('are not offered %s', async (_where, by, change) => {
    const made = await openCourse(false, by);
    const { workspace, store } = made;
    if (workspace.info && 'info' in change) workspace.info = { ...workspace.info, ...change.info };
    if (store.course && 'course' in change) store.course = { ...store.course, ...change.course };
    if ('days' in change) passTo(change.days);
    expect(store.canTrackProgress).toBe(by === 'reader');
    await openTab(made);
    expect(screen.queryByTestId('plan-week')).not.toBeNull();
    expect(screen.queryByTestId('plan-today-lectures')).toBeNull();
  });

  it('stay out once the reader has signed out in another tab', async () => {
    const made = await openCourse();
    // A reader of their own: the page remembers who has left.
    const userId = 'signed-out-reader';
    made.store.members = made.store.members.map((member) => ({ ...member, userId }));
    if (made.workspace.me) made.workspace.me = { ...made.workspace.me, id: userId };
    localStorage.setItem(VIEW_READER, userId);
    await openTab(made);
    localStorage.clear();
    await add();
    expect(told()).toHaveTextContent('이 브라우저에 계획을 저장하지 못해');
    expect(localStorage.getItem(keyOf(made))).toBeNull();
  });
});
