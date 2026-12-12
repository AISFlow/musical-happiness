/**
 * What a calendar view is showing: a month or a week, the
 * month in view, and the day picked. Kept above the parts that draw them, so
 * that a window that changes size and swaps the grid of bars for the small
 * grid or the list of a week does not take them along.
 *
 * Month or week is remembered on the device, for each reader and view
 * (lib/state/view-looks.ts): it is the reader's way of looking, not the view's,
 * and the server keeps no field for it; a reader without an account keeps
 * it for the visit. The month and the day are the screen's only: a new load
 * starts at today.
 */
import {
  firstOf,
  inMonth,
  monthOf,
  shiftMonth,
  weekOf,
  weeksOfMonth,
  type Month,
} from '$lib/logic/calendar.ts';
import { readStored } from '$lib/device-storage.ts';
import { addDays, type CalendarDate } from '$lib/logic/dates.ts';
import type { Weekday } from '$lib/logic/regional.ts';
import { keepLook, lookKey } from '$lib/state/view-looks.ts';

export type Scale = 'month' | 'week' | 'week-time' | 'day-time';

export function isTimeGrid(scale: Scale): boolean {
  return scale === 'week-time' || scale === 'day-time';
}

const VALID_SCALES = new Set<string>(['month', 'week', 'week-time', 'day-time']);
/** A calendar's scale among a reader's ways of looking at a view. */
const SCALE_LOOK = 'calendar-scale';

/** Month, week, or time-grid scale for each reader and view, as this device remembers it. */
class Scales {
  /** By reader and view: what this page read or set, the one without an account's too. */
  readonly #read = $state<Record<string, Scale>>({});

  get(reader: string | undefined, viewId: string): Scale {
    const known = this.#read[`${reader ?? ''}:${viewId}`];
    if (known) return known;
    // Nothing remembered: a month.
    const stored = reader ? readStored(lookKey(reader, SCALE_LOOK, viewId)) : null;
    return stored && VALID_SCALES.has(stored) ? (stored as Scale) : 'month';
  }

  set(reader: string | undefined, viewId: string, scale: Scale): void {
    this.#read[`${reader ?? ''}:${viewId}`] = scale;
    // Storage off or full, no reader, or another signed in here since: kept for the visit.
    keepLook(reader, SCALE_LOOK, viewId, scale);
  }
}

/** Month, week, or time-grid scale of every calendar view, as this device remembers them. */
export const scales = new Scales();

export class Period {
  readonly #viewId: string;
  readonly #reader: string | undefined;
  month = $state<Month>({ year: 1970, month: 1 });
  selected = $state<CalendarDate>('1970-01-01' as CalendarDate);
  /** First day of the 3-day narrow time-grid window. */
  threeDayStart = $state<CalendarDate>('1970-01-01' as CalendarDate);

  /** The calendar of `viewId` as `reader` looks at it: none on a public link. */
  constructor(viewId: string, today: CalendarDate, reader?: string) {
    this.#viewId = viewId;
    this.#reader = reader;
    this.month = monthOf(today);
    this.selected = today;
    this.threeDayStart = today;
  }

  get scale(): Scale {
    return scales.get(this.#reader, this.#viewId);
  }

  set scale(scale: Scale) {
    scales.set(this.#reader, this.#viewId, scale);
    // A month shown again is the month of the day picked; 3-day window stays around it.
    this.month = monthOf(this.selected);
    this.#keepThreeDayAround(this.selected);
  }

  #keepThreeDayAround(date: CalendarDate): void {
    const last = addDays(this.threeDayStart, 2);
    if (date < this.threeDayStart) this.threeDayStart = date;
    else if (date > last) this.threeDayStart = addDays(date, -2);
  }

  /** The weeks or visible day slice drawn for the active scale. */
  weeks(weekStart: Weekday, narrow = false): CalendarDate[][] {
    if (this.scale === 'day-time') return [[this.selected]];
    if (this.scale === 'week-time' && narrow) {
      return [[this.threeDayStart, addDays(this.threeDayStart, 1), addDays(this.threeDayStart, 2)]];
    }
    if (this.scale === 'week' || this.scale === 'week-time') {
      return [weekOf(this.selected, weekStart)];
    }
    return weeksOfMonth(this.month, weekStart);
  }

  /** Picks a day; a day of another month brings that month into view. */
  select(date: CalendarDate): void {
    this.selected = date;
    if (!inMonth(date, this.month)) this.month = monthOf(date);
    this.#keepThreeDayAround(date);
  }

  /** Steps forward or back by one period of the active scale. */
  step(by: number, today: CalendarDate, narrow = false): void {
    if (this.scale === 'day-time') {
      this.select(addDays(this.selected, by));
      return;
    }
    if (this.scale === 'week-time' && narrow) {
      const next = addDays(this.threeDayStart, by * 3);
      this.threeDayStart = next;
      this.selected = next;
      if (!inMonth(next, this.month)) this.month = monthOf(next);
      return;
    }
    if (this.scale === 'week' || this.scale === 'week-time') {
      this.select(addDays(this.selected, by * 7));
      return;
    }
    this.month = shiftMonth(this.month, by);
    this.selected = inMonth(today, this.month) ? today : firstOf(this.month);
    this.threeDayStart = this.selected;
  }

  goTo(today: CalendarDate): void {
    this.month = monthOf(today);
    this.selected = today;
    this.threeDayStart = today;
  }
}
