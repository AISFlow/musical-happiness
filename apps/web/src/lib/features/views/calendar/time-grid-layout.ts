/**
 * Pure time-grid layout, DST-safe wall-clock arithmetic, overlap column
 * packing, and drag/resize/slot-creation calculations for the day and week
 * time-grid calendar modes.
 *
 * Nothing here reads the device clock or time zone: the reader's IANA time
 * zone is always an explicit parameter, so identical inputs produce identical
 * coordinates under UTC, Asia/Seoul, America/New_York, and Pacific/Kiritimati.
 */
import { compareSpans, type Segment, type Span } from '$lib/logic/calendar.ts';
import { instantOfWallTime, wallTimeOf } from '$lib/logic/date-entry.ts';
import {
  addDays,
  daysBetween,
  endOfDay,
  startOfDay,
  type CalendarDate,
  type DateValue,
} from '$lib/logic/dates.ts';
import { cardProperty, parseDateValue, type Card, type PropertyTemplate } from '$lib/logic/wire.ts';

export const HOURS_PER_DAY = 24;
export const MINUTES_PER_DAY = HOURS_PER_DAY * 60;
export const HOUR_HEIGHT_PX = 60;
export const GRID_HEIGHT_PX = HOURS_PER_DAY * HOUR_HEIGHT_PX;
/** Initial scroll anchor: 08:00 on the 00:00–24:00 grid. */
export const INITIAL_SCROLL_HOUR = 8;
/** Default timed block duration when a card carries `from` without `to` (1 hour). */
export const DEFAULT_DURATION_MINUTES = 60;
export const DEFAULT_DURATION_MS = DEFAULT_DURATION_MINUTES * 60_000;
/** Drag/resize snapping interval in minutes. */
export const SNAP_MINUTES = 15;
/** Single-click slot snapping interval in minutes. */
export const CLICK_SNAP_MINUTES = 30;
/** Minimum duration for a resized or dragged timed block in minutes. */
export const MIN_DURATION_MINUTES = 15;
/** Minimum visual span in minutes when a repeated DST hour collapses wall-clock difference. */
const MIN_VISUAL_MINUTES = 15;

/** One timed card segment placed on a single visible day column. */
export interface TimedBlock {
  id: string;
  date: CalendarDate;
  /** Wall-clock start minute within `date` (`0`..`1439`). */
  startMin: number;
  /** Wall-clock end minute within `date` (`1`..`1440`, always `> startMin`). */
  endMin: number;
  /** Underlying start instant of the card. */
  startInstant: number;
  /** Effective end instant (`to`, or `from + 1h` when `to` is absent). */
  endInstant: number;
  /** Whether the stored value explicitly has a `to` instant. */
  hasExplicitEnd: boolean;
  /** Card began before `date` (00:00). */
  continuesBefore: boolean;
  /** Card continues past `date` (24:00). */
  continuesAfter: boolean;
  /** 0-based overlap column within its connected cluster. */
  column: number;
  /** How many contiguous overlap columns this block spans (`>= 1`). */
  colSpan: number;
  /** Total overlap columns in its connected cluster (`>= 1`). */
  columnCount: number;
}

/** Input segment before overlap column packing. */
export interface TimedSegmentInput {
  id: string;
  date: CalendarDate;
  startMin: number;
  endMin: number;
  startInstant: number;
  endInstant: number;
  hasExplicitEnd: boolean;
  continuesBefore: boolean;
  continuesAfter: boolean;
  order: number;
}

/** Partitioned layout of cards across the visible columns of a time grid. */
export interface TimeGridLayout {
  /** All-day (`Point::Date`, or non-writable date property) segments in the top strip. */
  allDay: Segment[];
  /** Number of all-day rows needed (`>= 0`). */
  allDayLanes: number;
  /** Per-day timed blocks packed into non-overlapping columns, keyed by `CalendarDate`. */
  byDay: Map<CalendarDate, TimedBlock[]>;
}

/** Position of the current-time horizontal red indicator line. */
export interface NowPosition {
  dayIndex: number;
  date: CalendarDate;
  /** Wall-clock minute of day (`0`..`1439`). */
  minute: number;
}

/**
 * Converts `(date, minuteOfDay)` in `timeZone` to an epoch millisecond instant.
 * `minuteOfDay === 1440` represents midnight at the start of the next day.
 */
export function instantAtMinute(date: CalendarDate, minuteOfDay: number, timeZone: string): number {
  const clamped = Math.max(0, Math.min(MINUTES_PER_DAY, Math.round(minuteOfDay)));
  if (clamped >= MINUTES_PER_DAY) return startOfDay(addDays(date, 1), timeZone);
  return instantOfWallTime(
    { date, hour: Math.floor(clamped / 60), minute: clamped % 60 },
    timeZone,
  );
}

/** Clamps and rounds a minute value to the nearest multiple of `step`. */
export function snapMinute(rawMinute: number, step: number = SNAP_MINUTES): number {
  const rounded = Math.round(rawMinute / step) * step;
  return Math.max(0, Math.min(MINUTES_PER_DAY, rounded));
}

/** Converts a vertical pixel offset inside the 24-hour grid into raw minutes (`0`..`1440`). */
export function minuteFromOffsetY(offsetY: number, gridHeight: number): number {
  if (gridHeight <= 0 || !Number.isFinite(offsetY)) return 0;
  return Math.max(0, Math.min(MINUTES_PER_DAY, (offsetY / gridHeight) * MINUTES_PER_DAY));
}

/** Current-time indicator coordinates if `nowMs` falls on one of the displayed `days`. */
export function nowPosition(
  nowMs: number,
  days: readonly CalendarDate[],
  timeZone: string,
): NowPosition | undefined {
  const wall = wallTimeOf(nowMs, timeZone);
  const dayIndex = days.indexOf(wall.date);
  if (dayIndex === -1) return undefined;
  return { dayIndex, date: wall.date, minute: wall.hour * 60 + wall.minute };
}

/**
 * Lays out all-day spans across an arbitrary number of visible days (1, 3, or 7),
 * assigning each span the topmost free row across its columns.
 */
export function layAllDay(days: readonly CalendarDate[], spans: readonly Span[]): Segment[] {
  const start = days[0];
  const end = days.at(-1);
  const count = days.length;
  if (!start || !end || count === 0) return [];
  const here = spans
    .map((span, order) => ({ span, order }))
    .filter(({ span }) => span.first <= end && span.last >= start)
    .sort((a, b) => compareSpans(a.span, b.span) || a.order - b.order);
  const taken: boolean[][] = [];
  return here.map(({ span }) => {
    const column = Math.max(0, daysBetween(start, span.first));
    const until = Math.min(count - 1, daysBetween(start, span.last));
    let lane = 0;
    const free = (row: boolean[] | undefined): boolean =>
      !row || row.slice(column, until + 1).every((cell) => !cell);
    while (!free(taken[lane])) lane += 1;
    const row = (taken[lane] ??= Array.from({ length: count }, () => false));
    for (let at = column; at <= until; at += 1) row[at] = true;
    return {
      id: span.id,
      lane,
      column,
      length: until - column + 1,
      fromBefore: span.first < start,
      toAfter: span.last > end,
    };
  });
}

/**
 * Packs a single day's timed segments into non-overlapping columns.
 *
 * Connected overlap clusters are solved independently so an isolated event
 * occupies 100% width (`columnCount: 1`). Within each cluster, blocks take the
 * leftmost free column and then expand rightward across any adjacent columns
 * that hold no time-overlapping block.
 */
export function layoutDayBlocks(inputs: readonly TimedSegmentInput[]): TimedBlock[] {
  if (inputs.length === 0) return [];
  const sorted = [...inputs].sort(
    (a, b) =>
      a.startMin - b.startMin ||
      b.endMin - b.startMin - (a.endMin - a.startMin) ||
      a.startInstant - b.startInstant ||
      a.order - b.order ||
      a.id.localeCompare(b.id),
  );

  // Partition into connected overlap clusters.
  const clusters: TimedSegmentInput[][] = [];
  let current: TimedSegmentInput[] = [];
  let clusterEnd = -1;
  for (const item of sorted) {
    if (current.length > 0 && item.startMin >= clusterEnd) {
      clusters.push(current);
      current = [];
      clusterEnd = -1;
    }
    current.push(item);
    clusterEnd = Math.max(clusterEnd, item.endMin);
  }
  if (current.length > 0) clusters.push(current);

  const result: TimedBlock[] = [];
  for (const cluster of clusters) {
    const colEnds: number[] = [];
    const byColumn: TimedSegmentInput[][] = [];
    const placed: { item: TimedSegmentInput; column: number }[] = [];

    for (const item of cluster) {
      let col = colEnds.findIndex((end) => end <= item.startMin);
      if (col === -1) {
        col = colEnds.length;
        colEnds.push(item.endMin);
        byColumn.push([]);
      } else {
        colEnds[col] = item.endMin;
      }
      byColumn[col]?.push(item);
      placed.push({ item, column: col });
    }

    const columnCount = colEnds.length;
    for (const { item, column } of placed) {
      let colSpan = 1;
      for (let next = column + 1; next < columnCount; next += 1) {
        const blocked = byColumn[next]?.some(
          (other) => other.startMin < item.endMin && other.endMin > item.startMin,
        );
        if (blocked) break;
        colSpan += 1;
      }
      result.push({
        id: item.id,
        date: item.date,
        startMin: item.startMin,
        endMin: item.endMin,
        startInstant: item.startInstant,
        endInstant: item.endInstant,
        hasExplicitEnd: item.hasExplicitEnd,
        continuesBefore: item.continuesBefore,
        continuesAfter: item.continuesAfter,
        column,
        colSpan,
        columnCount,
      });
    }
  }
  return result;
}

/** Projects one timed interval `[startInstant, endInstant)` onto a specific day's wall-clock minutes. */
function clipTimedToDay(
  id: string,
  date: CalendarDate,
  dayStart: number,
  dayEnd: number,
  startInstant: number,
  endInstant: number,
  hasExplicitEnd: boolean,
  order: number,
  timeZone: string,
): TimedSegmentInput | undefined {
  if (startInstant >= dayEnd || endInstant <= dayStart) return undefined;
  const continuesBefore = startInstant < dayStart;
  const continuesAfter = endInstant > dayEnd;

  let startMin: number;
  if (continuesBefore) {
    startMin = 0;
  } else {
    const wall = wallTimeOf(startInstant, timeZone);
    startMin = wall.date === date ? wall.hour * 60 + wall.minute : 0;
  }

  let endMin: number;
  if (continuesAfter || endInstant === dayEnd) {
    endMin = MINUTES_PER_DAY;
  } else {
    const wall = wallTimeOf(endInstant, timeZone);
    endMin = wall.date === date ? wall.hour * 60 + wall.minute : MINUTES_PER_DAY;
  }

  // Across a fall-back repeated hour (e.g. 01:30 EDT -> 01:30 EST), wall-clock
  // endMin can be <= startMin even though endInstant > startInstant.
  if (endMin <= startMin) {
    const realMinutes = Math.max(
      MIN_VISUAL_MINUTES,
      Math.round((endInstant - startInstant) / 60_000),
    );
    endMin = Math.min(MINUTES_PER_DAY, startMin + realMinutes);
    if (endMin <= startMin) startMin = Math.max(0, endMin - 1);
  }

  return {
    id,
    date,
    startMin,
    endMin,
    startInstant,
    endInstant,
    hasExplicitEnd,
    continuesBefore,
    continuesAfter,
    order,
  };
}

/**
 * Separates cards into all-day strip segments (`Point::Date` or non-date
 * properties) and per-day timed blocks (`Point::Time`), laying out both.
 */
export function buildTimeGridLayout(
  cards: readonly Card[],
  spans: readonly Span[],
  template: PropertyTemplate | undefined,
  days: readonly CalendarDate[],
  timeZone: string,
): TimeGridLayout {
  const byDayInputs = new Map<CalendarDate, TimedSegmentInput[]>(days.map((day) => [day, []]));
  const dayBounds = days.map((date) => ({
    date,
    start: startOfDay(date, timeZone),
    end: endOfDay(date, timeZone),
  }));

  const allDaySpans: Span[] = [];
  const cardById = new Map(cards.map((card, index) => [card.id, { card, order: index }]));

  for (const span of spans) {
    const entry = cardById.get(span.id);
    if (!entry) continue;
    if (template?.type !== 'date') {
      allDaySpans.push(span);
      continue;
    }
    const parsed = parseDateValue(cardProperty(entry.card, template.id));
    if (parsed.from?.instant === undefined) {
      allDaySpans.push(span);
      continue;
    }
    const startInstant = parsed.from.instant;
    const hasExplicitEnd = parsed.to?.instant !== undefined && parsed.to.instant > startInstant;
    const endInstant = hasExplicitEnd
      ? (parsed.to?.instant ?? startInstant + DEFAULT_DURATION_MS)
      : startInstant + DEFAULT_DURATION_MS;

    for (const bound of dayBounds) {
      const clipped = clipTimedToDay(
        span.id,
        bound.date,
        bound.start,
        bound.end,
        startInstant,
        endInstant,
        hasExplicitEnd,
        entry.order,
        timeZone,
      );
      if (clipped) byDayInputs.get(bound.date)?.push(clipped);
    }
  }

  const allDay = layAllDay(days, allDaySpans);
  const allDayLanes = allDay.reduce((max, seg) => Math.max(max, seg.lane + 1), 0);
  const byDay = new Map<CalendarDate, TimedBlock[]>();
  for (const day of days) {
    byDay.set(day, layoutDayBlocks(byDayInputs.get(day) ?? []));
  }
  return { allDay, allDayLanes, byDay };
}

/** Guarantees a timed `DateValue` has `to > from` even across a DST spring-forward gap. */
function timedRangeValue(
  date: CalendarDate,
  startMin: number,
  endMin: number,
  timeZone: string,
  minMinutes: number,
): DateValue {
  const from = instantAtMinute(date, startMin, timeZone);
  const candidateTo = instantAtMinute(date, endMin, timeZone);
  const fallbackMs = Math.max(minMinutes, endMin - startMin) * 60_000;
  const to = candidateTo > from ? candidateTo : from + fallbackMs;
  return { from: { instant: from }, to: { instant: to } };
}

/** Computes a snapped 1-hour timed range for clicking an empty time slot. */
export function slotRangeFromClick(
  date: CalendarDate,
  clickMin: number,
  timeZone: string,
  snap: number = CLICK_SNAP_MINUTES,
): { startMin: number; endMin: number; value: DateValue } {
  const clamped = Math.max(0, Math.min(MINUTES_PER_DAY - 1, clickMin));
  const rawStart = Math.floor(clamped / snap) * snap;
  const startMin = Math.min(MINUTES_PER_DAY - snap, rawStart);
  const endMin = Math.min(MINUTES_PER_DAY, startMin + DEFAULT_DURATION_MINUTES);
  return { startMin, endMin, value: timedRangeValue(date, startMin, endMin, timeZone, snap) };
}

/** Computes a snapped `from`~`to` timed range from dragging vertically in a day column. */
export function slotRangeFromDrag(
  date: CalendarDate,
  anchorMin: number,
  currentMin: number,
  timeZone: string,
  snap: number = SNAP_MINUTES,
): { startMin: number; endMin: number; value: DateValue } {
  const anchorSlot = Math.max(
    0,
    Math.min(MINUTES_PER_DAY - snap, Math.floor(anchorMin / snap) * snap),
  );
  let startMin: number;
  let endMin: number;
  if (currentMin >= anchorSlot) {
    startMin = anchorSlot;
    const ceiled = Math.ceil(currentMin / snap) * snap;
    endMin = Math.min(MINUTES_PER_DAY, Math.max(startMin + snap, ceiled));
  } else {
    startMin = Math.max(0, Math.floor(currentMin / snap) * snap);
    endMin = Math.min(MINUTES_PER_DAY, anchorSlot + snap);
  }
  return { startMin, endMin, value: timedRangeValue(date, startMin, endMin, timeZone, snap) };
}

/**
 * Moves a card's value to start on `targetDay` at `targetStartMin` (wall-clock
 * minutes in `timeZone`), preserving its real duration in milliseconds when it
 * already carries `to`. Moving an all-day or empty card onto the time grid
 * converts it to a 1-hour timed block.
 */
export function movedTimeValue(
  value: DateValue,
  targetDay: CalendarDate,
  targetStartMin: number,
  timeZone: string,
): DateValue {
  const clampedStart = Math.max(
    0,
    Math.min(MINUTES_PER_DAY - MIN_DURATION_MINUTES, targetStartMin),
  );
  const from = instantAtMinute(targetDay, clampedStart, timeZone);
  if (value.from?.instant === undefined) {
    return { from: { instant: from }, to: { instant: from + DEFAULT_DURATION_MS } };
  }
  if (value.to?.instant === undefined || value.to.instant <= value.from.instant) {
    return { from: { instant: from } };
  }
  const durationMs = value.to.instant - value.from.instant;
  return { from: { instant: from }, to: { instant: from + durationMs } };
}

/**
 * Resizes the end of a timed card to `(endDay, targetEndMin)` in `timeZone`,
 * enforcing a minimum duration of `minMinutes` so `to` is strictly after `from`.
 */
export function resizedTimeValue(
  value: DateValue,
  endDay: CalendarDate,
  targetEndMin: number,
  timeZone: string,
  minMinutes: number = MIN_DURATION_MINUTES,
): DateValue {
  const from = value.from?.instant;
  if (from === undefined) return value;
  const clampedEnd = Math.max(minMinutes, Math.min(MINUTES_PER_DAY, targetEndMin));
  const candidate = instantAtMinute(endDay, clampedEnd, timeZone);
  const to = Math.max(from + minMinutes * 60_000, candidate);
  return { from: { instant: from }, to: { instant: to } };
}
