/**
 * Lectures at a speed, the days they take, exams ahead, what a redistribution would do, the
 * days of a course, and the length its lectures get in the plan of a day.
 */
import { describe, expect, it } from 'vitest';

import {
  STUDY_DAYS_ALL,
  STUDY_DAYS_WEEKDAYS as WEEKDAYS,
  type AmountUnit,
} from '$lib/logic/course-schedule.ts';
import { calendarDate } from '$lib/logic/dates.ts';
import {
  AS_RECORDED,
  dailyNeed,
  dDayLabel,
  examDays,
  lecturePaceKey,
  lecturePaceOf,
  minutesAtSpeed,
  nextStudyDay,
  PLAY_SPEEDS,
  previewRedistribution,
  roadmapDays,
  speedLabel,
  studyLoad,
  targetOfGoal,
  type PlannedUnit,
  type RoadmapFilter,
} from '$lib/logic/lecture-pacing.ts';
import { planItems } from '$lib/logic/today-plan-items.ts';
import { MAX_DURATION_MIN } from '$lib/logic/today-time-blocks.ts';

/** A Wednesday. */
const TODAY = calendarDate(2026, 12, 30);

const unit = (
  unitId: string,
  effectiveDate: string | null,
  some: Partial<PlannedUnit> = {},
): PlannedUnit & { overdue: boolean } => ({
  unitId,
  amount: 42,
  amountUnit: 'minutes',
  completed: false,
  scheduledDate: effectiveDate,
  effectiveDate,
  overdue: effectiveDate !== null && effectiveDate < TODAY && !some.completed,
  ...some,
});

describe('a pace', () => {
  it('is kept by learner and course, and read back only as one that is offered', () => {
    expect(lecturePaceKey('u1', 'c1')).toBe('fvoci:lecture-pace:u1:c1');
    expect(lecturePaceOf({ speed: 1.4, bufferMin: 15 })).toEqual({ speed: 1.4, bufferMin: 15 });
    expect(lecturePaceOf({ speed: 3, bufferMin: 15 })).toEqual({ speed: 1, bufferMin: 15 });
    for (const other of [undefined, null, 'fast', 2, [], { speed: '2', bufferMin: -1 }]) {
      expect(lecturePaceOf(other)).toEqual(AS_RECORDED);
    }
    expect(PLAY_SPEEDS.map(speedLabel)).toEqual('0.75x 1.0x 1.25x 1.4x 1.5x 1.75x 2.0x'.split(' '));
  });

  it('takes the minutes a speed makes, rounded up once and never by a float’s error', () => {
    expect([42, 210, 58].map((minutes) => minutesAtSpeed(minutes, 1.4))).toEqual([30, 150, 42]);
    expect(minutesAtSpeed(45, 0.75)).toBe(60);
    expect(minutesAtSpeed(0, 2)).toBe(0);
  });

  it('keeps a review for each timed lecture, and counts no minutes for the others', () => {
    const units = [
      unit('a', null, { amount: 58 }),
      unit('b', null, { amount: 75 }),
      unit('c', null, { amountUnit: 'pages' }),
      unit('d', null, { amount: null, amountUnit: null }),
    ];
    expect(studyLoad(units, { speed: 1.4, bufferMin: 15 })).toEqual({
      lectures: 4,
      timed: 2,
      rawMinutes: 133,
      minutes: 95 + 30,
    });
  });
});

describe('the days of study', () => {
  const pace = { speed: 1.4, bufferMin: 0 };
  /** Ten lectures of 42 minutes: 30 each at the pace. */
  const ten = Array.from({ length: 10 }, (_, at) => unit(String(at), null));
  const load = studyLoad(ten, pace);
  const lectures = (...minutes: (number | null)[]): PlannedUnit[] =>
    minutes.map((amount, at) => unit(String(at), null, { amount }));

  it('needs so much each day, and nothing can be told without one', () => {
    expect(dailyNeed(load, 7)).toEqual({ lectures: 1.5, minutes: 43 });
    expect(dailyNeed(load, 0)).toBeUndefined();
  });

  it.each([
    ['lectures', 5, WEEKDAYS, '2026-12-31'],
    // Over the weekend, on to Monday and Tuesday.
    ['lectures', 2, WEEKDAYS, '2027-01-05'],
    ['lectures', 2, STUDY_DAYS_ALL, '2027-01-03'],
    ['minutes', 60, WEEKDAYS, '2027-01-05'],
    ['minutes', 480, WEEKDAYS, '2026-12-30'],
    ['lectures', 0, WEEKDAYS, undefined],
    ['lectures', 21, WEEKDAYS, undefined],
    ['minutes', 29, WEEKDAYS, undefined],
    ['minutes', 60, 0, undefined],
  ] as const)('is done at %s %i a day of %i on %s', (kind, perDay, studyDays, expected) => {
    expect(targetOfGoal(ten, pace, { kind, perDay }, TODAY, studyDays)?.date).toBe(expected);
  });

  it('has no end where nothing is left, or nothing has a length to count', () => {
    const goal = { kind: 'minutes', perDay: 60 } as const;
    for (const units of [[], lectures(null, null)]) {
      expect(targetOfGoal(units, AS_RECORDED, goal, TODAY, WEEKDAYS)).toBeUndefined();
    }
    expect(
      targetOfGoal([], AS_RECORDED, { ...goal, kind: 'lectures' }, TODAY, 127),
    ).toBeUndefined();
  });

  it('counts whole lectures a day, as they are then dealt out', () => {
    const goal = { kind: 'minutes', perDay: 60 } as const;
    const four = lectures(45, 45, 45, 45);
    const target = targetOfGoal(four, AS_RECORDED, goal, TODAY, STUDY_DAYS_ALL);
    // The fourth study day, not the third that 180 / 60 makes.
    expect(target).toEqual({ date: '2027-01-02', peakMinutes: undefined });
    const window = { from: TODAY, target: calendarDate(2027, 1, 2), studyDays: STUDY_DAYS_ALL };
    expect(previewRedistribution(four, 'mine', window, AS_RECORDED)?.after).toEqual({
      ...{ first: TODAY, last: '2027-01-02', peakLectures: 1, peakMinutes: 45 },
    });
  });

  it('tells of the day a short lecture is dealt to with a long one, and adds no months for it', () => {
    const course = lectures(5, ...Array.from({ length: 20 }, () => 58));
    const done = (perDay: number) =>
      targetOfGoal(course, AS_RECORDED, { kind: 'minutes', perDay }, TODAY, STUDY_DAYS_ALL);
    // The 21st study day; the 5 and the first 58 minutes stay on one day.
    expect(done(60)).toEqual({ date: '2027-01-19', peakMinutes: 63 });
    // Room for the short one beside a long one: 20 days, and none over.
    expect(done(90)).toEqual({ date: '2027-01-18', peakMinutes: undefined });
  });

  it('tells of the lectures that come together on a day past a goal of lectures', () => {
    const goal = { kind: 'lectures', perDay: 2 } as const;
    const uneven = lectures(60, 60, 5, 5, 5, 5);
    const target = targetOfGoal(uneven, AS_RECORDED, goal, TODAY, STUDY_DAYS_ALL);
    // One, one and four of them, though six at two a day are three days.
    expect(target).toEqual({ date: '2027-01-01', peakLectures: 4, peakMinutes: 20 });
    const window = { from: TODAY, target: calendarDate(2027, 1, 1), studyDays: STUDY_DAYS_ALL };
    const dealt = previewRedistribution(uneven, 'mine', window, AS_RECORDED)?.after;
    expect(dealt?.peakLectures).toBe(target?.peakLectures);
    // The time is the fullest day's own, and none where one of its lectures has no known
    // length (25 minutes are of five of the six): one on another day takes nothing from it.
    const long = (...minutes: (number | null)[]) =>
      targetOfGoal(lectures(...minutes), AS_RECORDED, goal, TODAY, 127);
    expect(long(200, 5, null, 5, 5, 5, 5)).toMatchObject({ peakLectures: 6, peakMinutes: 0 });
    expect(long(null, 200, 5, 5, 5, 5, 5)).toMatchObject({ peakLectures: 5, peakMinutes: 25 });
    // A redistribution previewed tells the longest day of all: no time wherever a lecture has no
    // known length, be its day the lightest of them (the last, after one of two hours).
    const seen = (...minutes: (number | null)[]) =>
      previewRedistribution(lectures(...minutes), 'mine', window, AS_RECORDED)?.after.peakMinutes;
    expect([seen(200, 5, null, 5, 5, 5, 5), seen(null, 200, 5, 5, 5, 5, 5)]).toEqual([0, 0]);
    const two = ['a', 'b'].map((id) => unit(id, TODAY, { amount: 60 }));
    const longest = (amount: number | null) => {
      const dated = [...two, unit('c', '2026-12-31', { amount })];
      return previewRedistribution(dated, 'mine', window, AS_RECORDED)?.before?.peakMinutes;
    };
    expect([longest(20), longest(null)]).toEqual([120, 0]);
    const pages = [...lectures(1), ...lectures(null, null, null, null)].map((unit, at) => ({
      ...unit,
      ...{ unitId: `p${at}`, amount: at === 0 ? 900 : 1, amountUnit: 'pages' as const },
    }));
    const once = { kind: 'lectures', perDay: 3 } as const;
    expect(targetOfGoal(pages, AS_RECORDED, once, TODAY, 127)).toMatchObject({ peakMinutes: 0 });
    for (const even of [lectures(60, 60, 60, 60, 60), lectures(null, null, null)]) {
      const kept = targetOfGoal(even, AS_RECORDED, goal, TODAY, STUDY_DAYS_ALL);
      expect(kept?.peakLectures).toBeUndefined();
      expect(kept?.peakMinutes).toBeUndefined();
    }
  });

  it('gives a day more where that keeps the units dealt out within the goal', () => {
    const units = lectures(20, 20, 50, 50, 50);
    const goal = { kind: 'minutes', perDay: 90 } as const;
    // Three days hold them in their order, and would be dealt 100 minutes on one of them.
    const three = { from: TODAY, target: calendarDate(2027, 1, 1), studyDays: STUDY_DAYS_ALL };
    expect(previewRedistribution(units, 'mine', three, AS_RECORDED)?.after.peakMinutes).toBe(100);
    expect(targetOfGoal(units, AS_RECORDED, goal, TODAY, STUDY_DAYS_ALL)).toEqual({
      ...{ date: '2027-01-02', peakMinutes: undefined },
    });
  });

  it('leaves a lecture longer than the goal a day of its own, and is not held up by it', () => {
    const goal = { kind: 'minutes', perDay: 60 } as const;
    expect(targetOfGoal(lectures(90, 90), AS_RECORDED, goal, TODAY, STUDY_DAYS_ALL)).toEqual({
      ...{ date: '2026-12-31', peakMinutes: undefined },
    });
  });

  it('goes on to the next study day over the weekend and the year', () => {
    expect(nextStudyDay(TODAY, WEEKDAYS)).toBe('2026-12-31');
    expect(nextStudyDay(calendarDate(2027, 1, 1), WEEKDAYS)).toBe('2027-01-04');
    // There is no day after the last one a date can be.
    const last = calendarDate(9999, 12, 31);
    expect(nextStudyDay(last, STUDY_DAYS_ALL)).toBeUndefined();
    expect(nextStudyDay(calendarDate(9999, 12, 30), STUDY_DAYS_ALL)).toBe(last);
    expect(
      targetOfGoal(ten, pace, { kind: 'lectures', perDay: 1 }, last, STUDY_DAYS_ALL),
    ).toBeUndefined();
  });
});

it('tells how far each exam is, by date, without those that have none', () => {
  const exams = [
    { id: 'c', title: '수능', examDate: '2027-05-21' },
    { id: 'x', title: '미정', examDate: null },
    { id: 'a', title: '지난 시험', examDate: '2026-12-27' },
    { id: 'b', title: '오늘 시험', examDate: TODAY },
  ];
  expect(examDays(exams, TODAY).map(({ id, days }) => `${id} ${dDayLabel(days)}`)).toEqual([
    'a D+3',
    'b D-Day',
    'c D-142',
  ]);
});

describe('a redistribution', () => {
  const units = [
    unit('done', '2026-12-28', { completed: true }),
    unit('late', '2026-12-28'),
    unit('mine', '2026-12-31', { scheduledDate: '2026-12-29' }),
    unit('none', null),
  ];
  const days = { from: TODAY, target: calendarDate(2027, 1, 1), studyDays: WEEKDAYS };

  it('previews the days the server deals, of the units it deals them to', () => {
    const mine = previewRedistribution(units, 'mine', days, { speed: 1.4, bufferMin: 15 });
    expect(mine).toEqual({
      moved: 2,
      before: { first: '2026-12-28', last: '2026-12-31', peakLectures: 1, peakMinutes: 45 },
      after: { first: '2026-12-30', last: '2027-01-01', peakLectures: 1, peakMinutes: 45 },
    });
    // Four units over three days: the 30th, the 31st, the 31st and the 1st, each another day.
    expect(previewRedistribution(units, 'shared', days, AS_RECORDED)).toEqual({
      moved: 4,
      before: { first: '2026-12-28', last: '2026-12-29', peakLectures: 2, peakMinutes: 84 },
      after: { first: '2026-12-30', last: '2027-01-01', peakLectures: 2, peakMinutes: 84 },
    });
  });

  it('has nothing to show without a unit or a study day, and moves nothing itself', () => {
    const copy = structuredClone(units);
    expect(previewRedistribution([], 'shared', days, AS_RECORDED)).toBeUndefined();
    expect(
      previewRedistribution(units, 'mine', { ...days, studyDays: 0 }, AS_RECORDED),
    ).toBeUndefined();
    expect(units).toEqual(copy);
  });
});

describe('the days of a course', () => {
  const units = [
    unit('none', null),
    unit('next', '2027-01-04'),
    unit('late', '2026-12-28'),
    unit('done', '2026-12-28', { completed: true }),
    unit('now', TODAY),
  ];
  const exams = examDays(
    [
      { id: 'e1', title: '6월 모의평가', examDate: '2027-01-02' },
      { id: 'e2', title: '쪽지 시험', examDate: TODAY },
    ],
    TODAY,
  );
  const shown = (filter: RoadmapFilter, completed = true): string[] =>
    roadmapDays(units, exams, { filter, completed, today: TODAY }).map(
      (day) =>
        `${day.date ?? '-'}: ${[...day.units.map((one) => one.unitId), ...day.exams.map((one) => one.id)].join(' ')}`,
    );

  it('runs by date with the exams on theirs, the units without one last', () => {
    expect(shown('all')).toEqual([
      '2026-12-28: late done',
      '2026-12-30: now e2',
      '2027-01-02: e1',
      '2027-01-04: next',
      '-: none',
    ]);
    expect(shown('all', false)[0]).toBe('2026-12-28: late');
  });

  it('shows the overdue, today’s, those to come, or those without a day', () => {
    expect(shown('overdue')).toEqual(['2026-12-28: late']);
    expect(shown('today')).toEqual(['2026-12-30: now e2']);
    expect(shown('upcoming')).toEqual(['2027-01-02: e1', '2027-01-04: next']);
    expect(shown('unscheduled')).toEqual(['-: none']);
    // Nothing to study today, and an exam all the same.
    const studied = { filter: 'today', completed: true, today: TODAY } as const;
    expect(roadmapDays([], exams, studied)).toEqual([
      { date: TODAY, units: [], exams: [exams.find((exam) => exam.id === 'e2')] },
    ]);
  });
});

it('plans a lecture of today for as long as it is, on the grid of the plan', () => {
  const planned = (amount: number | null, amountUnit: AmountUnit | null): number | undefined => {
    const lecture = { workspace: { workspaceId: 'w' }, unitId: 'u', courseId: 'c', title: '' };
    const units = [{ ...lecture, courseTitle: '', amount, amountUnit }];
    const place = { workspaceId: 'w', today: TODAY, timeZone: 'UTC' };
    return planItems({ units, cards: [], reviews: [], meetings: [] }, [], place)[0]?.durationMin;
  };
  expect([58, 5, 9_000].map((minutes) => planned(minutes, 'minutes'))).toEqual([
    60,
    15,
    MAX_DURATION_MIN,
  ]);
  expect([planned(32, 'pages'), planned(0, 'minutes'), planned(null, null)]).toEqual([45, 45, 45]);
});
