/** The seven days of a schedule from today on (`studyWeek`). */
import { describe, expect, it } from 'vitest';

import { calendarDate } from '$lib/logic/dates.ts';
import { examDays } from '$lib/logic/lecture-pacing.ts';
import { studyWeek } from '$lib/logic/study-week.ts';

const today = calendarDate(2026, 12, 30);
const pace = { speed: 1.5, bufferMin: 15 };
const lecture = (effectiveDate: string | null, amount: number | null) => ({
  effectiveDate,
  amount,
  amountUnit: 'minutes' as const,
});

describe('the week from today', () => {
  it('has what each day holds at the pace, into the next year, and nothing outside it', () => {
    const units = [
      lecture('2026-12-29', 60),
      lecture('2026-12-30', 60),
      lecture('2026-12-30', null),
      lecture('2027-01-05', 90),
      lecture('2027-01-06', 60),
      lecture(null, 60),
    ];
    const week = studyWeek(units, [], { today, pace, studyDays: undefined });
    expect(week.map(({ date, load }) => [date, load.lectures, load.minutes])).toEqual([
      ['2026-12-30', 2, 55],
      ['2026-12-31', 0, 0],
      ['2027-01-01', 0, 0],
      ['2027-01-02', 0, 0],
      ['2027-01-03', 0, 0],
      ['2027-01-04', 0, 0],
      ['2027-01-05', 1, 75],
    ]);
    expect(week.some((day) => day.isRest)).toBe(false);
  });

  it('rests on the days that are none of the course’s, and has the exams of its own days', () => {
    const exams = examDays(
      [
        { id: 'a', title: '모의평가', examDate: '2027-01-02' },
        { id: 'b', title: '수능', examDate: '2027-11-18' },
      ],
      today,
    );
    // Monday to Friday.
    const week = studyWeek([], exams, { today, pace, studyDays: 0b0011111 });
    expect(week.filter((day) => day.isRest).map((day) => day.date)).toEqual([
      '2027-01-02',
      '2027-01-03',
    ]);
    expect(week.flatMap((day) => day.exams.map((exam) => [day.date, exam.title]))).toEqual([
      ['2027-01-02', '모의평가'],
    ]);
  });
});
