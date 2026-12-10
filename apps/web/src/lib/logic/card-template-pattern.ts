/**
 * Pure types and formatting helpers for database card templates (`{{date}}`,
 * `{{week}}` live title preview, and recurrence validation).
 */

export type TemplateRecurrenceKind = 'daily' | 'weekly' | 'monthly';

export interface TemplateRecurrence {
  kind: TemplateRecurrenceKind;
  /**
   * 1=Mon..7=Sun for `weekly`, 1..31 for `monthly` (the server takes the last day of a
   * shorter month), omitted for `daily`.
   */
  day?: number;
  /** `HH:MM` (24-hour local wall clock). */
  time: string;
  /** Validated IANA time zone (e.g. `Asia/Seoul`). */
  tz: string;
}

/** Formats ISO calendar date (`YYYY-MM-DD`) and ISO week (`YYYY-Www`) in `timeZone`. */
export function localDateAndWeek(now: Date, timeZone?: string): { date: string; week: string } {
  let year = now.getUTCFullYear();
  let month = now.getUTCMonth() + 1;
  let day = now.getUTCDate();
  if (timeZone) {
    try {
      const parts = new Intl.DateTimeFormat('en-CA', {
        timeZone,
        year: 'numeric',
        month: '2-digit',
        day: '2-digit',
      }).formatToParts(now);
      const get = (type: string): number =>
        Number(parts.find((p) => p.type === type)?.value ?? '0');
      const y = get('year');
      const m = get('month');
      const d = get('day');
      if (y > 0 && m > 0 && d > 0) [year, month, day] = [y, m, d];
    } catch {
      year = now.getUTCFullYear();
      month = now.getUTCMonth() + 1;
      day = now.getUTCDate();
    }
  }
  const date = `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
  const utc = new Date(Date.UTC(year, month - 1, day));
  const weekday = utc.getUTCDay() || 7;
  utc.setUTCDate(utc.getUTCDate() + 4 - weekday);
  const isoYear = utc.getUTCFullYear();
  const yearStart = new Date(Date.UTC(isoYear, 0, 1));
  const weekNum = Math.ceil(((utc.getTime() - yearStart.getTime()) / 86_400_000 + 1) / 7);
  const week = `${String(isoYear).padStart(4, '0')}-W${String(weekNum).padStart(2, '0')}`;
  return { date, week };
}

/** Renders `{{date}}` and `{{week}}` tokens in a card template title pattern. */
export function renderCardTemplateTitle(
  pattern: string,
  fallbackName: string,
  now = new Date(),
  timeZone?: string,
): string {
  const source = pattern.trim() || fallbackName.trim();
  if (!source) return '';
  const { date, week } = localDateAndWeek(now, timeZone);
  return source.replaceAll('{{date}}', date).replaceAll('{{week}}', week);
}

/** Common IANA time zones offered in the recurring card template editor. */
export const COMMON_TEMPLATE_TIMEZONES = [
  'Asia/Seoul',
  'Asia/Tokyo',
  'UTC',
  'America/New_York',
  'America/Los_Angeles',
  'Europe/London',
  'Europe/Berlin',
] as const;

/** Validates `HH:MM` 24-hour clock strings (`00:00`..`23:59`). */
export function isValidRecurrenceTime(value: string): boolean {
  const match = /^(\d{2}):(\d{2})$/.exec(value.trim());
  if (!match) return false;
  const hour = Number(match[1]);
  const minute = Number(match[2]);
  return hour >= 0 && hour <= 23 && minute >= 0 && minute <= 59;
}

/** Whether a recurrence draft is complete and valid to submit. */
export function isValidTemplateRecurrence(rec: TemplateRecurrence): boolean {
  if (!isValidRecurrenceTime(rec.time)) return false;
  if (!rec.tz.trim()) return false;
  if (rec.kind === 'weekly') return rec.day !== undefined && rec.day >= 1 && rec.day <= 7;
  if (rec.kind === 'monthly') return rec.day !== undefined && rec.day >= 1 && rec.day <= 31;
  return true;
}

/**
 * Whether two schedules are the same: a template's schedule is sent with an edit only as
 * it changes, since one sent again is counted again from now.
 */
export function sameRecurrence(
  a: TemplateRecurrence | undefined,
  b: TemplateRecurrence | undefined,
): boolean {
  if (!a || !b) return a === b;
  return a.kind === b.kind && a.day === b.day && a.time === b.time && a.tz === b.tz;
}
