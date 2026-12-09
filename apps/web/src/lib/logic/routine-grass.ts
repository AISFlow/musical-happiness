/**
 * What a routine's charts draw, as numbers: the 53 ISO weeks of its grass (a
 * column a week, Monday on top), the level 0–4 of each day, and the line of a
 * metric over the last 30 or 90 days with its target, average and trend.
 * Pure: the components draw it in SVG, with no charting library.
 */
import {
  addDays,
  daysBetween,
  isDone,
  mondayOf,
  type DayValue,
  type RoutineKindWord,
} from './routine-days.ts';

/** Weeks of the grass: this one and the 52 before it. */
export const GRASS_WEEKS = 53;

export interface GrassCell {
  readonly date: string;
  /** Column (week, oldest first) and row (0 Monday … 6 Sunday). */
  readonly week: number;
  readonly weekday: number;
  /** After today: drawn as nothing. */
  readonly future: boolean;
}

/** The cells of the grass ending in the week of `today`, by week then weekday. */
export function grassCells(today: string, weeks = GRASS_WEEKS): GrassCell[] {
  const start = addDays(mondayOf(today), -7 * (weeks - 1));
  const cells: GrassCell[] = [];
  for (let week = 0; week < weeks; week += 1) {
    for (let weekday = 0; weekday < 7; weekday += 1) {
      const date = addDays(start, week * 7 + weekday);
      cells.push({ date, week, weekday, future: date > today });
    }
  }
  return cells;
}

/** The level of a day: 0 none; a habit checked 4; a metric by how far it came. */
export function grassLevel(
  kind: RoutineKindWord,
  target: number,
  value: number,
): 0 | 1 | 2 | 3 | 4 {
  if (!(value > 0)) return 0;
  if (kind === 'check') return 4;
  if (isDone(kind, target, value)) return value >= target * 1.5 ? 4 : 3;
  return value >= target / 2 ? 2 : 1;
}

/** The first day of each month in the grass, by the week it starts in: the labels above it. */
export function monthStarts(cells: readonly GrassCell[]): { week: number; month: number }[] {
  const starts: { week: number; month: number }[] = [];
  for (const cell of cells) {
    if (cell.date.endsWith('-01')) {
      starts.push({ week: cell.week, month: Number(cell.date.slice(5, 7)) });
    }
  }
  return starts;
}

export interface Sparkline {
  /** SVG path of the days with a value, a gap where a day has none. */
  readonly path: string;
  /** The y of the target and of the average; the average of the days with a value. */
  readonly targetY: number;
  readonly averageY: number;
  readonly average: number;
  /** Days logged in the span, and the trend of their least-squares line. */
  readonly logged: number;
  readonly trend: 'up' | 'down' | 'flat';
  /** The point of the last day logged, to mark it. */
  readonly last: { x: number; y: number } | undefined;
}

/**
 * The line of `days` over the `span` days to `today`, drawn in `width` ×
 * `height` with a margin of `pad`, the scale from 0 to the largest of the
 * values and the target (with room above it).
 */
export function sparkline(
  days: readonly DayValue[],
  today: string,
  span: number,
  target: number,
  size: { width: number; height: number; pad: number },
): Sparkline {
  const first = addDays(today, -(span - 1));
  const values = new Map<number, number>();
  for (const day of days) {
    const at = daysBetween(first, day.date);
    if (at >= 0 && at < span && day.value > 0) values.set(at, day.value);
  }
  const top = Math.max(target, ...values.values()) * 1.15 || 1;
  const { width, height, pad } = size;
  const x = (at: number) => pad + (span <= 1 ? 0 : (at * (width - 2 * pad)) / (span - 1));
  const y = (value: number) => height - pad - (value / top) * (height - 2 * pad);
  let path = '';
  let previous = -2;
  let last: { x: number; y: number } | undefined;
  const points: [number, number][] = [];
  for (let at = 0; at < span; at += 1) {
    const value = values.get(at);
    if (value === undefined) continue;
    const point = { x: x(at), y: y(value) };
    path += `${at === previous + 1 ? 'L' : 'M'}${point.x.toFixed(1)} ${point.y.toFixed(1)}`;
    previous = at;
    last = point;
    points.push([at, value]);
  }
  const average = points.length ? points.reduce((sum, [, v]) => sum + v, 0) / points.length : 0;
  return {
    path,
    targetY: y(target),
    averageY: y(average),
    average,
    logged: points.length,
    trend: trendOf(points, top),
    last,
  };
}

/** The sign of the least-squares slope, flat under 1% of the scale a week. */
function trendOf(points: readonly [number, number][], top: number): 'up' | 'down' | 'flat' {
  if (points.length < 3) return 'flat';
  const n = points.length;
  const meanX = points.reduce((sum, [at]) => sum + at, 0) / n;
  const meanY = points.reduce((sum, [, v]) => sum + v, 0) / n;
  let num = 0;
  let den = 0;
  for (const [at, value] of points) {
    num += (at - meanX) * (value - meanY);
    den += (at - meanX) ** 2;
  }
  const weekly = den === 0 ? 0 : (num / den) * 7;
  if (Math.abs(weekly) < top * 0.01) return 'flat';
  return weekly > 0 ? 'up' : 'down';
}
