/**
 * Pure formatting, grouping, and tag normalization helpers for the lazy
 * Journal feature (`features/journal/`).
 */
import { CalendarDateTime, fromAbsolute, toZoned } from '@internationalized/date';

import { dateOfInstant, parseCalendarDate, type CalendarDate } from '$lib/logic/dates.ts';
import {
  JOURNAL_MAX_TAGS,
  JOURNAL_TAG_MAX_CHARS,
  type JournalEntrySummary,
} from '$lib/state/journal-types.ts';

export interface JournalDayGroup {
  readonly date: CalendarDate;
  readonly entries: readonly JournalEntrySummary[];
}

const CONTROL_CHAR = /\p{Cc}/u;

/** Groups already-sorted timeline entries by local calendar day (`YYYY-MM-DD`). */
export function groupEntriesByDay(
  entries: readonly JournalEntrySummary[],
  timeZone: string | undefined,
): JournalDayGroup[] {
  const tz = timeZone || Intl.DateTimeFormat().resolvedOptions().timeZone;
  const groups: { date: CalendarDate; entries: JournalEntrySummary[] }[] = [];
  for (const entry of entries) {
    const day = dateOfInstant(entry.recordedAt, tz);
    const last = groups.at(-1);
    if (last?.date === day) last.entries.push(entry);
    else groups.push({ date: day, entries: [entry] });
  }
  return groups;
}

/** Short `HH:MM` wall-clock time for a timeline entry row. */
export function formatEntryTime(
  ms: number,
  locale: string,
  timeZone: string | undefined,
  hourCycle: 'h12' | 'h23' | undefined,
): string {
  return new Intl.DateTimeFormat(locale, {
    hour: '2-digit',
    minute: '2-digit',
    ...(timeZone ? { timeZone } : {}),
    ...(hourCycle ? { hourCycle } : {}),
  }).format(new Date(ms));
}

/** Formats epoch ms into a `<input type="datetime-local">` value (`YYYY-MM-DDTHH:MM`) in `timeZone`. */
export function toDateTimeLocal(ms: number, timeZone?: string): string {
  const tz = timeZone || Intl.DateTimeFormat().resolvedOptions().timeZone;
  const zoned = fromAbsolute(ms, tz);
  const pad = (n: number, width = 2): string => String(n).padStart(width, '0');
  return `${pad(zoned.year, 4)}-${pad(zoned.month)}-${pad(zoned.day)}T${pad(zoned.hour)}:${pad(zoned.minute)}`;
}

/** Parses a `<input type="datetime-local">` value in `timeZone` back into epoch ms (years 0001..9999). */
export function fromDateTimeLocal(value: string, timeZone?: string): number | undefined {
  const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2}))?$/.exec(value);
  if (!match || match[1] === '0000') return undefined;
  const [year, month, day, hour, minute, second] = [
    Number(match[1]),
    Number(match[2]),
    Number(match[3]),
    Number(match[4]),
    Number(match[5]),
    match[6] ? Number(match[6]) : 0,
  ];
  if (
    !parseCalendarDate(`${match[1]}-${match[2]}-${match[3]}`) ||
    hour > 23 ||
    minute > 59 ||
    second > 59
  ) {
    return undefined;
  }
  const tz = timeZone || Intl.DateTimeFormat().resolvedOptions().timeZone;
  try {
    const dt = new CalendarDateTime(year, month, day, hour, minute, second);
    const ms = toZoned(dt, tz).toDate().getTime();
    return Number.isFinite(ms) ? ms : undefined;
  } catch {
    return undefined;
  }
}

/** Normalizes a typed tag (reject control chars, trim, strip `#`, collapse spaces, NFC, lowercase). */
export function normalizeTagInput(raw: string): string | undefined {
  if (CONTROL_CHAR.test(raw)) return undefined;
  const clean = raw
    .trim()
    .replace(/^#+/, '')
    .trim()
    .replace(/\s+/g, ' ')
    .normalize('NFC')
    .toLowerCase();
  if (!clean || Array.from(clean).length > JOURNAL_TAG_MAX_CHARS) return undefined;
  return clean;
}

/** Adds `raw` to `existing` respecting normalization, deduplication, and `JOURNAL_MAX_TAGS`. */
export function addNormalizedTag(existing: readonly string[], raw: string): string[] | undefined {
  if (existing.length >= JOURNAL_MAX_TAGS) return undefined;
  const clean = normalizeTagInput(raw);
  if (!clean || existing.includes(clean)) return undefined;
  return [...existing, clean];
}
