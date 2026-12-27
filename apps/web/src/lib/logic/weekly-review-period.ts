/** The weeks and months a review is written of, on the reader's own calendar. */
import type { CalendarDate } from './dates.ts';
import type { Weekday } from './regional.ts';
import { periodBounds, shiftPeriod, type TimePeriodBounds } from './time.ts';

export const REVIEW_PERIODS = ['thisWeek', 'lastWeek', 'thisMonth', 'lastMonth'] as const;
export type ReviewPeriod = (typeof REVIEW_PERIODS)[number];

export interface ReviewSpan extends TimePeriodBounds {
  readonly length: 'week' | 'month';
  /** The last day of the period that has come: today, in one under way. */
  readonly lastDayYet: CalendarDate;
}

export function reviewSpan(
  period: ReviewPeriod,
  today: CalendarDate,
  timeZone: string,
  weekStart: Weekday,
): ReviewSpan {
  const length = period === 'thisWeek' || period === 'lastWeek' ? 'week' : 'month';
  const past = period === 'lastWeek' || period === 'lastMonth';
  const anchor = past ? shiftPeriod(today, length, -1) : today;
  const bounds = periodBounds(anchor, length, timeZone, weekStart);
  return { ...bounds, length, lastDayYet: bounds.lastDay < today ? bounds.lastDay : today };
}

export const isWithin = (instant: number, span: Pick<ReviewSpan, 'from' | 'to'>): boolean =>
  instant >= span.from && instant <= span.to;
