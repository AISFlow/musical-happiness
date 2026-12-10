/**
 * Deterministic template token substitution for declarative `/button` (`/버튼`)
 * actions (`action-button-schema.ts`).
 *
 * Replaces only the closed token set `{{today}}`, `{{now}}`, and `{{caller}}`
 * in a single pass (so substituted values are never re-expanded). All date and
 * time formatting takes an explicit IANA `timeZone` — never device local time.
 */
import { isTimeZone } from '../logic/regional.ts';

/** Inputs governing deterministic substitution of action button templates. */
export interface ActionTemplateContext {
  /** Instant at which the button was clicked (`new Date()`). */
  readonly now: Date;
  /** Reader's resolved IANA time zone (e.g. `Asia/Seoul`, `UTC`, `America/Los_Angeles`). */
  readonly timeZone: string;
  /** Display name of the clicking user. */
  readonly caller: string;
}

const TOKEN_PATTERN = /\{\{(today|now|caller)\}\}/g;

function resolvedTimeZone(timeZone: string): string {
  return timeZone !== '' && isTimeZone(timeZone) ? timeZone : 'UTC';
}

/** Formats `now` as `YYYY-MM-DD` in the given IANA `timeZone`. */
export function formatActionDate(now: Date, timeZone: string): string {
  const zone = resolvedTimeZone(timeZone);
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone: zone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  }).formatToParts(now);
  const year = parts.find((part) => part.type === 'year')?.value ?? '1970';
  const month = parts.find((part) => part.type === 'month')?.value ?? '01';
  const day = parts.find((part) => part.type === 'day')?.value ?? '01';
  return `${year}-${month}-${day}`;
}

/** Formats `now` as `YYYY-MM-DD HH:mm` (24-hour clock) in the given IANA `timeZone`. */
export function formatActionDateTime(now: Date, timeZone: string): string {
  const zone = resolvedTimeZone(timeZone);
  const date = formatActionDate(now, zone);
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone: zone,
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).formatToParts(now);
  const rawHour = parts.find((part) => part.type === 'hour')?.value ?? '00';
  const hour = rawHour === '24' ? '00' : rawHour;
  const minute = parts.find((part) => part.type === 'minute')?.value ?? '00';
  return `${date} ${hour}:${minute}`;
}

/**
 * Replaces `{{today}}`, `{{now}}`, and `{{caller}}` in `template` in a single
 * pass without evaluating any code or expanding nested placeholders.
 */
export function renderActionTemplate(template: string, context: ActionTemplateContext): string {
  if (!template.includes('{{')) return template;
  const today = formatActionDate(context.now, context.timeZone);
  const now = formatActionDateTime(context.now, context.timeZone);
  const caller = context.caller;
  return template.replace(TOKEN_PATTERN, (_match, token: string) => {
    switch (token) {
      case 'today':
        return today;
      case 'now':
        return now;
      case 'caller':
        return caller;
      default:
        return '';
    }
  });
}
