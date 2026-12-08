/**
 * Pure formatting, grouping, and tag normalization helpers for the lazy
 * Journal feature (`features/journal/`).
 */
import { dateOfInstant, type CalendarDate } from '$lib/logic/dates.ts';
import {
  JOURNAL_MAX_TAGS,
  JOURNAL_TAG_MAX_CHARS,
  type JournalEntrySummary,
} from '$lib/state/journal-types.ts';

export interface JournalDayGroup {
  readonly date: CalendarDate;
  readonly entries: readonly JournalEntrySummary[];
}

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

/** Formats epoch ms into a `<input type="datetime-local">` value (`YYYY-MM-DDTHH:MM`). */
export function toDateTimeLocal(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number): string => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** Parses a `<input type="datetime-local">` value back into epoch ms; undefined if invalid. */
export function fromDateTimeLocal(value: string): number | undefined {
  if (!value) return undefined;
  const parsed = new Date(value).getTime();
  return Number.isFinite(parsed) && parsed > 0 ? parsed : undefined;
}

/** Normalizes a typed tag (trim, strip leading `#`, lowercase); undefined when empty/too long. */
export function normalizeTagInput(raw: string): string | undefined {
  const clean = raw.trim().replace(/^#+/, '').trim().toLowerCase();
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
