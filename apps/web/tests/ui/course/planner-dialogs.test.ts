/**
 * The dialogs of the planner. The schedule's (`CourseScheduleDialog`): one day that all of it is
 * counted from, and the day that holds more than was meant. Many lectures made at once
 * (`BulkLectureDialog`): what is refused before anything is made,
 * what is left of a batch that stopped, a create whose answer was lost, an opening closed on a
 * batch under way, and the one step of undo that a batch is. And the row of a lecture: the
 * schedule's (`ScheduleLectureRow`) in a space of one's own, and today's (`LearningTodayView`).
 */
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';

import BulkLectureDialog from '$lib/features/course/BulkLectureDialog.svelte';
import CourseScheduleDialog from '$lib/features/course/CourseScheduleDialog.svelte';
import CourseScheduleTab from '$lib/features/course/CourseScheduleTab.svelte';
import LearningTodayView from '$lib/features/course/LearningTodayView.svelte';
import { comparePlaces } from '$lib/logic/page-tree.ts';
import { BackendError } from '$lib/state/backend.ts';
import type { CourseStore } from '$lib/state/course.svelte.ts';
import { LearningTodayStore } from '$lib/state/learning-today.svelte.ts';

import { settle } from '../../state/support.ts';

import { day, openCourse, usePlannerCourse } from './planner-course.ts';

usePlannerCourse();

async function openDialog() {
  const made = await openCourse();
  const shown = render(BulkLectureDialog, { props: { open: true, course: made.store } });
  await screen.findByTestId('bulk-syllabus');
  return { ...made, shown };
}
const paste = (text: string) =>
  fireEvent.input(screen.getByTestId('bulk-syllabus'), { target: { value: text } });
const submit = () => fireEvent.click(screen.getByTestId('bulk-submit'));
/** The units of the course past the five it is opened with, in the order they were made. */
const added = (store: CourseStore): string[] =>
  store.units
    .filter((unit) => !/^(1단원|0\d강 (극한|연속|미분|적분))$/.test(unit.title))
    .map(({ title, amount }) => (amount ? `${title} ${amount}` : title));

describe('the schedule being set', () => {
  const field = (name: string) => screen.getByTestId<HTMLInputElement>(`schedule-${name}-date`);
  const fill = (name: string, value: string) => fireEvent.input(field(name), { target: { value } });

  it('is counted and dealt out from one day, a start to come before today', async () => {
    const { store } = await openCourse();
    render(CourseScheduleDialog, { props: { open: true, course: store } });
    await screen.findByTestId('course-schedule-dialog');
    const from = (): (string | undefined)[] => [
      field('from').value,
      screen.getByTestId('pace-from').textContent.slice(0, 10),
      /\d{4}-\d\d-\d\d/.exec(screen.getByTestId('redistribute-after-mine').textContent)?.[0],
    ];
    for (const key of ['sat', 'sun']) {
      await fireEvent.click(screen.getByTestId(`schedule-day-${key}`));
    }
    await fill('target', day(12));
    expect(from()).toEqual([day(0), day(0), day(0)]);
    await fill('start', day(4));
    expect(from()).toEqual([day(4), day(4), day(4)]);
    await fill('from', day(2));
    expect(from()).toEqual([day(2), day(2), day(2)]);
  });

  it('tells of the day that will hold more than the minutes meant for one', async () => {
    const { store, chapterId, backend } = await openCourse();
    for (const { id, kind } of store.units) {
      if (kind === 'unit') await backend.course.deleteUnit(store.courseId, id);
    }
    for (const amount of [5, ...Array.from({ length: 20 }, () => 58)]) {
      const lecture = { kind: 'unit', title: `${amount}`, amount, amountUnit: 'minutes' } as const;
      await backend.course.createUnit(store.courseId, { ...lecture, parentId: chapterId });
    }
    await store.schedule.refresh();
    render(CourseScheduleDialog, { props: { open: true, course: store } });
    const kind = await screen.findByTestId('pace-goal-kind');
    for (const key of ['sat', 'sun']) {
      await fireEvent.click(screen.getByTestId(`schedule-day-${key}`));
    }
    await fireEvent.change(kind, { target: { value: 'minutes' } });
    const perDay = screen.getByTestId('pace-goal-per-day');
    await fireEvent.input(perDay, { target: { value: '60' } });
    expect(screen.getByTestId('pace-goal-date')).toHaveTextContent(day(20));
    expect(screen.getByTestId('pace-goal-peak')).toHaveTextContent('1시간 3분');
    await fireEvent.input(perDay, { target: { value: '90' } });
    expect(screen.queryByTestId('pace-goal-peak')).toBeNull();
    // One a day, and two of them on the first.
    await fireEvent.change(kind, { target: { value: 'lectures' } });
    await fireEvent.input(perDay, { target: { value: '1' } });
    expect(screen.getByTestId('pace-goal-peak')).toHaveTextContent(
      '하루 최대 2강(1시간 3분)이 되어 하루 목표 1강을 넘습니다.',
    );
    // Counted in pages, their time is not known, and none is told.
    for (const { id, kind: is, amount } of store.units) {
      if (is === 'unit') await store.schedule.patchUnitMeta(id, { amount, amountUnit: 'pages' });
    }
    await waitFor(() => {
      expect(screen.getByTestId('pace-goal-peak')).toHaveTextContent(
        '하루 최대 2강이 되어 하루 목표 1강을 넘습니다.',
      );
    });
  });
});

describe('what is listed', () => {
  it('is refused past 150 lectures, an empty title and an amount out of bounds', async () => {
    await openDialog();
    await paste(Array.from({ length: 151 }, (_, at) => `${at + 1}강 58분`).join('\n'));
    expect(screen.getByTestId('bulk-too-many')).toHaveTextContent('강의 150개');
    expect(screen.getByTestId('bulk-submit')).toBeDisabled();

    // Two lectures only, with more lines between them than are read.
    await paste(`1강 극한\n${'58분\n'.repeat(4_000)}2강 연속`);
    expect(screen.getByTestId('bulk-too-many')).toHaveTextContent('4,000줄까지만 읽습니다');
    expect(screen.getByTestId('bulk-submit')).toBeDisabled();

    await paste('1강 극한 58분');
    expect(screen.queryByTestId('bulk-too-many')).toBeNull();
    expect(screen.getByTestId('bulk-submit')).toBeEnabled();
    for (const [field, wrong, right] of [
      ['title', ' ', '1강'],
      ['amount', '0', '1'],
      ['amount', '100001', '100000'],
    ] as const) {
      const input = screen.getByTestId(`bulk-item-${field}`);
      await fireEvent.input(input, { target: { value: wrong } });
      expect(screen.getByTestId('bulk-submit')).toBeDisabled();
      await fireEvent.input(input, { target: { value: right } });
      expect(screen.getByTestId('bulk-submit')).toBeEnabled();
    }
  });

  it('may be 150 lectures and the new chapter they go in', async () => {
    await openDialog();
    await fireEvent.click(screen.getByTestId('bulk-mode-series'));
    await fireEvent.input(screen.getByTestId('bulk-series-to'), { target: { value: '150' } });
    await fireEvent.change(screen.getByTestId('bulk-series-chapter'), { target: { value: 'new' } });
    expect(screen.getAllByTestId('bulk-item')).toHaveLength(151);
    expect(screen.queryByTestId('bulk-too-many')).toBeNull();
    expect(screen.getByTestId('bulk-submit')).toBeEnabled();
  });

  it('counts a length typed for a lecture that had none as minutes', async () => {
    await openDialog();
    await paste('1강 극한');
    await fireEvent.input(screen.getByTestId('bulk-item-amount'), { target: { value: '90' } });
    expect(screen.getByTestId('bulk-totals')).toHaveTextContent('1시간 30분');
  });

  it('asks before it is lost, and not before anything is written', async () => {
    await openDialog();
    await fireEvent.click(screen.getByTestId('bulk-mode-series'));
    expect(screen.getAllByTestId('bulk-item')).toHaveLength(10);
    await fireEvent.click(screen.getByTestId('close-bulk-lectures'));
    await waitFor(() => {
      expect(screen.queryByTestId('bulk-lecture-dialog')).toBeNull();
    });
  });

  it('asks before what is written is lost', async () => {
    await openDialog();
    await paste('1강 극한 58분');
    await fireEvent.click(screen.getByTestId('close-bulk-lectures'));
    await settle();
    expect(screen.getByTestId('bulk-lecture-dialog')).toBeInTheDocument();
  });
});

describe('a batch', () => {
  it('keeps what a batch that stopped has left, and goes on from there', async () => {
    const { store } = await openCourse();
    const create = store.createUnit.bind(store);
    let made = 0;
    vi.spyOn(store, 'createUnit').mockImplementation((draft, groupId) =>
      (made += 1) === 3 ? Promise.resolve(undefined) : create(draft, groupId),
    );
    render(BulkLectureDialog, { props: { open: true, course: store } });
    const list = '2장. 수열\n1강 등차 50분\n2강 등비 40분\n3강 합 30분';
    await fireEvent.input(await screen.findByTestId('bulk-syllabus'), { target: { value: list } });
    expect(screen.getByTestId('bulk-totals')).toHaveTextContent(
      '장 1개 · 강의 3개 · 총 시간 2시간',
    );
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

  it('is not read anew from its source once something of it is made', async () => {
    const { store, backend } = await openDialog();
    const create = store.createUnit.bind(store);
    let asked = 0;
    vi.spyOn(store, 'createUnit').mockImplementation((draft, groupId) => {
      asked += 1;
      if (asked === 2) backend.course.failNext('createUnit', new BackendError(503));
      return create(draft, groupId);
    });
    await paste('2장. 수열\n1강 등차 50분');
    await submit();
    await waitFor(() => {
      expect(screen.getByTestId('bulk-start-over')).toBeEnabled();
    });
    for (const id of ['bulk-syllabus', 'bulk-default-minutes', 'bulk-mode-series']) {
      expect(screen.getByTestId(id)).toBeDisabled();
    }
    await fireEvent.click(screen.getByTestId('bulk-start-over'));
    await waitFor(() => {
      expect(screen.getByTestId('bulk-syllabus')).toHaveFocus();
    });
    expect(screen.getByTestId('bulk-syllabus')).toHaveValue('');
    expect(screen.queryAllByTestId('bulk-item')).toHaveLength(0);
    expect(added(store)).toEqual(['2장. 수열']);
  });

  it('takes for made what the server made though its answer was lost', async () => {
    const { store, backend } = await openDialog();
    const real = backend.course.createUnit.bind(backend.course);
    // The chapter, and later the second of two lectures alike, are made and never answered for.
    const lost = [1, 4];
    let sent = 0;
    vi.spyOn(backend.course, 'createUnit').mockImplementation(async (...args) => {
      sent += 1;
      const made = await real(...args);
      if (lost.includes(sent)) throw new BackendError(0);
      return made;
    });
    await paste('2장. 수열\n1강 등차 50분\n복습 30분\n복습 30분\n2강 등비 40분');
    for (let presses = 0; presses < 3; presses += 1) {
      await submit();
      await waitFor(() => {
        expect(screen.queryByTestId('bulk-stop')).toBeNull();
      });
      await settle();
    }
    const chapters = store.units.filter((unit) => unit.title === '2장. 수열');
    expect(chapters).toHaveLength(1);
    const lectures = store.units.filter((unit) => unit.parentId === chapters[0]?.id);
    expect(lectures.sort(comparePlaces).map((unit) => unit.title)).toEqual([
      ...['1강 등차', '복습', '복습', '2강 등비'],
    ]);
    expect(added(store)).toHaveLength(5);
    expect(sent).toBe(5);
  });

  it('makes again what was refused, and does not take a like one before it for it', async () => {
    const { store, backend } = await openDialog();
    const create = store.createUnit.bind(store);
    let asked = 0;
    vi.spyOn(store, 'createUnit').mockImplementation((draft, groupId) => {
      asked += 1;
      if (asked === 2) backend.course.failNext('createUnit', new BackendError(503));
      return create(draft, groupId);
    });
    await paste('복습 30분\n복습 30분');
    await submit();
    await waitFor(() => {
      expect(screen.getAllByTestId('bulk-item')).toHaveLength(1);
    });
    await submit();
    await waitFor(() => {
      expect(added(store)).toEqual(['복습 30', '복습 30']);
    });
  });

  it('closed on and opened again, tells nothing of itself in the new opening', async () => {
    const { store, shown } = await openDialog();
    let answer = (): void => undefined;
    const create = store.createUnit.bind(store);
    vi.spyOn(store, 'createUnit').mockImplementationOnce(async (draft, groupId) => {
      await new Promise<void>((resolve) => {
        answer = resolve;
      });
      return create(draft, groupId);
    });
    await paste('1강 등차 50분\n2강 등비 40분');
    await submit();
    await shown.rerender({ open: false });
    await shown.rerender({ open: true });
    await paste('9강 확률 20분\n10강 통계 20분');
    answer();
    await settle();
    expect(screen.getAllByTestId('bulk-item')).toHaveLength(2);
    expect(screen.getByTestId('bulk-status')).toHaveTextContent('');
    await submit();
    await waitFor(() => {
      expect(added(store)).toEqual(['1강 등차 50', '9강 확률 20', '10강 통계 20']);
    });
  });

  it('is one step of undo, brought back as it was, and read again once', async () => {
    const { store, backend, workspace } = await openDialog();
    const progress = vi.spyOn(backend.course, 'myProgress');
    const schedule = vi.spyOn(backend.course, 'schedule');
    await paste('2장. 수열\n1강 등차 50분\n2강 등비 40분\n3강 합 30분');
    await submit();
    await waitFor(() => {
      expect(screen.queryByTestId('bulk-lecture-dialog')).toBeNull();
    });
    await settle();
    expect([progress.mock.calls.length, schedule.mock.calls.length]).toEqual([1, 1]);
    const made = added(store);
    expect(made).toHaveLength(4);
    const ids = store.units.map((unit) => unit.id);

    await workspace.undo.undo();
    await settle();
    expect(added(store)).toEqual([]);
    await workspace.undo.redo();
    await settle();
    expect(added(store)).toEqual(made);
    expect(store.units.map((unit) => unit.id)).toEqual(ids);
  });
});

describe('a lecture’s row in a space of one’s own', () => {
  /** The schedule tab of a course in the reader's own space, and what its rows show. */
  async function openTab() {
    const made = await openCourse(true);
    const { store } = made;
    render(CourseScheduleTab, {
      props: { course: store, unitHref: () => '#', onOpenUnit: vi.fn(), onBulkAdd: vi.fn() },
    });
    const id = (title: string): string => store.units.find((one) => one.title === title)?.id ?? '';
    const inRow = (title: string, control: string) => {
      const row = document.querySelector<HTMLElement>(`[data-unit="${id(title)}"]`);
      return within(row ?? document.body).getByTestId<HTMLInputElement>(control);
    };
    const press = (title: string, control: string) => fireEvent.click(inRow(title, control));
    const isGiven = (title: string, date: string | null) =>
      waitFor(() => {
        const dates = { scheduledDate: date, myPlannedDate: null, effectiveDate: date };
        expect(store.schedule.unit(id(title))).toMatchObject(dates);
        // What its page shows is the unit's own.
        expect(store.units.find((one) => one.title === title)?.scheduledDate ?? null).toBe(date);
        expect(inRow(title, 'plan-my-date')).toHaveValue(date ?? '');
      });
    const isTold = (words: string) =>
      waitFor(() => {
        expect(screen.getByTestId('plan-told')).toHaveTextContent(words);
      });
    await isGiven('01강 극한', day(-2));
    return { ...made, id, inRow, press, isGiven, isTold };
  }

  it('gives the lecture its one date, as its page does, whichever way it is moved', async () => {
    const { store, id, inRow, press, isGiven, isTold } = await openTab();
    expect(inRow('01강 극한', 'plan-my-date')).toHaveAccessibleName('01강 극한: 예정일');

    // A day of the reader's own, as Today gives one, would go on hiding the date written here.
    await store.schedule.setUnitPlannedDate(id('01강 극한'), day(1));
    await settle();
    expect(inRow('01강 극한', 'plan-my-date')).toHaveValue(day(1));
    await press('01강 극한', 'plan-to-today');
    await isGiven('01강 극한', day(0));
    await isTold(day(0));

    await press('02강 연속', 'plan-next-day');
    await isGiven('02강 연속', day(1));
    const field = inRow('04강 적분', 'plan-my-date');
    await fireEvent.input(field, { target: { value: day(7) } });
    await fireEvent.keyDown(field, { key: 'Enter' });
    await isGiven('04강 적분', day(7));

    await press('01강 극한', 'plan-clear-date');
    await isGiven('01강 극한', null);
    expect(screen.getAllByTestId('plan-clear-date')).toHaveLength(3);
    await isTold('01강 극한: 날짜 없음');
  });

  it('shows the date the lecture has where a day of the reader’s own is not replaced', async () => {
    const { store, backend, workspace, id, press, isGiven, isTold } = await openTab();
    const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
    await store.schedule.setUnitPlannedDate(id('01강 극한'), day(1));
    await settle();

    // Neither is written: the day of the reader's own stays, and the date under it as well.
    backend.course.failNext('putUnitSchedule', new BackendError(503));
    await press('01강 극한', 'plan-to-today');
    await waitFor(() => {
      expect(report).toHaveBeenCalledOnce();
    });
    const kept = { scheduledDate: day(-2), myPlannedDate: day(1) };
    expect(store.schedule.unit(id('01강 극한'))).toMatchObject(kept);

    // The date is refused after that day was cleared: what is shown is what the lecture has.
    backend.course.failNext('patchUnit', new BackendError(400, { detail: 'scheduledDate' }));
    await press('01강 극한', 'plan-to-today');
    await waitFor(() => {
      expect(report).toHaveBeenCalledTimes(2);
    });
    await isGiven('01강 극한', day(-2));
    await isTold(`01강 극한: ${day(-2)}`);
  });

  it('is not given a day while all of them are dealt out, nor are they while it is', async () => {
    const { store, backend, id, inRow, isGiven } = await openTab();
    const dealt = { fromDate: day(0), targetDate: day(3), studyDays: 127 };
    const field = inRow('04강 적분', 'plan-my-date');
    await fireEvent.input(field, { target: { value: day(7) } });
    const write = vi.spyOn(backend.course, 'patchUnit');
    const real = backend.course.redistributeMySchedule.bind(backend.course);
    let release = (): void => undefined;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    const deal = vi.spyOn(backend.course, 'redistributeMySchedule');
    deal.mockImplementationOnce(async (...asked) => {
      await held;
      return real(...asked);
    });
    const dealing = store.schedule.redistributeMine(dealt);
    // Left with a day typed in it as the days began to be dealt out.
    await fireEvent.blur(field);
    expect(field).toHaveValue('');
    for (const control of ['plan-to-today', 'plan-next-day', 'plan-my-date']) {
      expect(inRow('04강 적분', control)).toBeDisabled();
    }
    release();
    expect((await dealing).ok).toBe(true);
    expect(write).not.toHaveBeenCalled();
    expect(store.schedule.unit(id('04강 적분'))?.myPlannedDate).toBe(day(3));

    const moving = store.schedule.setUnitPlannedDate(id('04강 적분'), null);
    expect(await store.schedule.redistributeMine(dealt)).toEqual({ ok: false });
    expect((await moving).ok).toBe(true);
    expect(deal).toHaveBeenCalledOnce();
    await isGiven('04강 적분', null);
  });
});

it('shows in either list of today where a lecture was paused, and nothing where it was not', async () => {
  const { store, workspace, backend, spaceId } = await openCourse();
  const id = (title: string): string => store.units.find((one) => one.title === title)?.id ?? '';
  await backend.course.patchUnit(store.courseId, id('04강 적분'), { scheduledDate: day(0) });
  for (const [title, lastPosition] of [
    ['01강 극한', 'p.118'],
    ['02강 연속', '24:15'],
  ] as const) {
    await backend.course.putUnitProgress(store.courseId, id(title), { lastPosition });
  }
  const learning = new LearningTodayStore(workspace);
  await learning.load(spaceId);
  const links = { unitHref: () => '#', onOpenUnit: vi.fn(), onRefresh: vi.fn() };
  render(LearningTodayView, {
    props: { store: learning, workspaceId: spaceId, timeZone: 'UTC', ...links },
  });
  const shown = (kind: string): (string | undefined)[][] =>
    screen
      .getAllByTestId(`learning-${kind}-item`)
      .map((item) =>
        ['learning-item-title', 'learning-item-position'].map((part) =>
          within(item).queryByTestId(part)?.textContent.replace(/\s+/g, ' ').trim(),
        ),
      );
  expect(shown('overdue')).toEqual([['01강 극한', '마지막 위치 p.118']]);
  expect(shown('today')).toEqual([
    ['02강 연속', '마지막 위치 24:15'],
    ['04강 적분', undefined],
  ]);
});
