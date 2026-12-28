/**
 * The two weeks ahead of the reader's work: how many cards are late, and how many are due on
 * today and on each of the thirteen days after it, by the day it is for the reader.
 */
import { addDays, type CalendarDate } from './dates.ts';
import { dueWindow, type WorkItem, type WorkReader } from './my-work.ts';

export const HORIZON_DAYS = 14;
/** A quiet fortnight has no full bars: one is full from this many cards on, or at the busiest day. */
const FULL_DAY = 5;

/** What the list may be narrowed to: what is late, or one day. */
export type HorizonKey = 'overdue' | CalendarDate;

export interface HorizonBucket {
  readonly key: HorizonKey;
  readonly count: number;
  /** How full its bar is, from 0 to 1, beside the busiest day; what is late may be past them all. */
  readonly share: number;
}

/** What is late, then each day of the horizon from `today`. */
export const horizonKeys = (today: CalendarDate): HorizonKey[] => [
  'overdue',
  ...Array.from({ length: HORIZON_DAYS }, (_, day) => addDays(today, day)),
];

/** Where a card is counted: a card done is never late, and one without a day is nowhere. */
export function horizonKeyOf(item: WorkItem, reader: WorkReader): HorizonKey | undefined {
  const window = dueWindow(item, reader);
  if (window === 'overdue') return 'overdue';
  return window === 'past' ? undefined : item.dueDay;
}

export function horizonOf(items: readonly WorkItem[], reader: WorkReader): HorizonBucket[] {
  const counts = new Map<HorizonKey, number>();
  for (const item of items) {
    const key = horizonKeyOf(item, reader);
    if (key) counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  const buckets = horizonKeys(reader.today).map((key) => ({ key, count: counts.get(key) ?? 0 }));
  const full = Math.max(FULL_DAY, ...buckets.slice(1).map(({ count }) => count));
  return buckets.map((one) => ({ ...one, share: Math.min(1, one.count / full) }));
}
