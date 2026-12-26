/**
 * Where overdue cards are moved: the day of each preset on the reader's own
 * calendar, and a due date moved whole so that its last day lands there.
 */
import { describe, expect, it } from 'vitest';

import { dateOfInstant, daysOf, type CalendarDate, type DateValue } from '$lib/logic/dates.ts';
import { wallTimeOf } from '$lib/logic/date-entry.ts';
import { dueOn, rescheduleDay } from '$lib/logic/today-reschedule.ts';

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

  it('keeps the time of day over a change of the clocks', () => {
    const NEW_YORK = 'America/New_York';
    const nineBefore = Date.UTC(2026, 2, 6, 14, 0);
    const moved = dueOn({ from: { instant: nineBefore } }, day('2026-03-09'), NEW_YORK);
    expect(moved.from?.instant).toBe(Date.UTC(2026, 2, 9, 13, 0));
  });
});
