/**
 * Where overdue cards are moved: the day of each preset on the reader's own
 * calendar, and a due date moved whole so that its last day lands there.
 */
import { describe, expect, it } from 'vitest';

import { dateOfInstant, daysOf, type CalendarDate, type DateValue } from '$lib/logic/dates.ts';
import { wallTimeOf } from '$lib/logic/date-entry.ts';
import { dayDeadline } from '$lib/logic/deadline.ts';
import { dueDay, dueOn, rescheduleDay } from '$lib/logic/today-reschedule.ts';

const day = (text: string): CalendarDate => text as CalendarDate;
const ZONES = ['UTC', 'Asia/Seoul', 'Pacific/Kiritimati', 'America/Los_Angeles'];

describe('the day of a preset', () => {
  it.each([
    ['2026-12-27', '2026-12-27', '2026-12-28', '2026-12-28', '2027-01-03'], // a Sunday
    ['2026-12-28', '2026-12-28', '2026-12-29', '2027-01-04', '2027-01-04'], // a Monday
    ['2026-12-30', '2026-12-30', '2026-12-31', '2027-01-04', '2027-01-06'], // a Wednesday
  ])('from %s', (today, same, tomorrow, monday, week) => {
    expect(rescheduleDay('today', day(today))).toBe(same);
    expect(rescheduleDay('tomorrow', day(today))).toBe(tomorrow);
    expect(rescheduleDay('nextMonday', day(today))).toBe(monday);
    expect(rescheduleDay('inAWeek', day(today))).toBe(week);
  });

  it('starts from the day it is for the reader, not in UTC', () => {
    const lateOnSaturdayInUtc = Date.UTC(2026, 11, 26, 20, 0);
    const todayIn = (zone: string): CalendarDate => dateOfInstant(lateOnSaturdayInUtc, zone);
    expect(rescheduleDay('tomorrow', todayIn('UTC'))).toBe('2026-12-27');
    expect(rescheduleDay('tomorrow', todayIn('Asia/Seoul'))).toBe('2026-12-28');
    expect(rescheduleDay('tomorrow', todayIn('America/Los_Angeles'))).toBe('2026-12-27');
  });
});

describe('a due date moved to a day', () => {
  const TARGET = day('2027-01-04');

  it.each(ZONES)('is due on that day and keeps its shape, in %s', (zone) => {
    const wholeDay: DateValue = { from: { date: day('2026-12-20') } };
    expect(dueOn(wholeDay, TARGET, zone)).toEqual({ from: { date: TARGET } });

    const range: DateValue = {
      from: { date: day('2026-12-18') },
      to: { date: day('2026-12-20') },
    };
    expect(dueOn(range, TARGET, zone)).toEqual({
      from: { date: '2027-01-02' },
      to: { date: TARGET },
    });

    const instant = Date.UTC(2026, 11, 20, 23, 30);
    const moved = dueOn({ from: { instant } }, TARGET, zone);
    expect(daysOf(moved, zone)?.last).toBe(TARGET);
    const { hour, minute } = wallTimeOf(moved.from?.instant ?? 0, zone);
    expect({ hour, minute }).toEqual({
      hour: wallTimeOf(instant, zone).hour,
      minute: wallTimeOf(instant, zone).minute,
    });
  });

  it.each([
    ['utc', 'UTC', '2027-01-04'],
    ['utc', 'Asia/Seoul', '2027-01-03'],
    ['utc', 'Pacific/Kiritimati', '2027-01-03'],
    ['utc', 'America/Los_Angeles', '2027-01-04'],
    ['aoe', 'UTC', '2027-01-03'],
    ['aoe', 'Asia/Seoul', '2027-01-03'],
    // 23:59 anywhere on earth is 01:59 there, two dates on.
    ['aoe', 'Pacific/Kiritimati', '2027-01-02'],
    ['aoe', 'America/Los_Angeles', '2027-01-03'],
  ] as const)('of %s deadlines, read in %s, is stored as %s', (mode, zone, date) => {
    const moved = dueOn({ from: { date: day('2026-12-20') } }, TARGET, zone, mode);
    expect(moved).toEqual({ from: { date } });
    expect(dateOfInstant(dayDeadline(day(date), mode), zone)).toBe(TARGET);
    expect(dueDay(moved, zone, mode)).toBe(TARGET);
  });

  it('moves a range of such deadlines whole, and a time of day to the day itself', () => {
    const range: DateValue = {
      from: { date: day('2026-12-18') },
      to: { date: day('2026-12-20') },
    };
    expect(dueOn(range, TARGET, 'Asia/Seoul', 'aoe')).toEqual({
      from: { date: '2027-01-01' },
      to: { date: '2027-01-03' },
    });
    const instant = Date.UTC(2026, 11, 20, 3, 0);
    const moved = dueOn({ from: { instant } }, TARGET, 'Asia/Seoul', 'aoe');
    expect(moved.from?.instant).toBe(Date.UTC(2027, 0, 4, 3, 0));
    expect(dueDay(moved, 'Asia/Seoul', 'aoe')).toBe(TARGET);
  });

  it('is on each day of a year for every reader, whatever their clocks do', () => {
    for (const zone of [...ZONES, 'America/New_York', 'Australia/Lord_Howe', 'Pacific/Apia']) {
      for (const mode of ['utc', 'aoe'] as const) {
        for (let at = 0; at < 366; at += 1) {
          const target = dateOfInstant(Date.UTC(2026, 0, 1 + at, 12), 'UTC');
          const moved = dueOn({ from: { date: day('2025-06-01') } }, target, zone, mode);
          expect(dueDay(moved, zone, mode), `${zone} ${mode}`).toBe(target);
        }
      }
    }
  });

  it('keeps the time of day over a change of the clocks', () => {
    const NEW_YORK = 'America/New_York';
    const nineBefore = Date.UTC(2026, 2, 6, 14, 0);
    const moved = dueOn({ from: { instant: nineBefore } }, day('2026-03-09'), NEW_YORK);
    expect(moved.from?.instant).toBe(Date.UTC(2026, 2, 9, 13, 0));
  });
});
