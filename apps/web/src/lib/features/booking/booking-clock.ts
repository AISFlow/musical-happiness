/**
 * A slot as a clock tells it: its day, its times and the zone they are in. A
 * slot across midnight is told with both days. Where the clocks change within
 * it, or go through an hour twice, a time is told with how far it is from UTC
 * then: 01:30 to 01:00 is half an hour on the night summer time ends.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { dateOfInstant } from '$lib/logic/dates.ts';
import { displayDayLong, displayTime, type DisplayContext } from '$lib/logic/format.ts';
import type { OpenSlot } from '$lib/state/booking-types.ts';

/** How far `timeZone` is from UTC at `instant`, as `GMT+9`; nothing where this browser does not know it. */
function offsetAt(timeZone: string, instant: number, locale: string): string | undefined {
  try {
    return new Intl.DateTimeFormat(locale, { timeZone, timeZoneName: 'shortOffset' })
      .formatToParts(instant)
      .find(({ type }) => type === 'timeZoneName')?.value;
  } catch {
    return undefined;
  }
}

const withOffset = (told: string, offset: string | undefined): string =>
  offset ? `${told} (${offset})` : told;

/**
 * `timeZone` with how far it is from UTC at `instant`, as `Asia/Seoul (GMT+9)`: a zone
 * whose clocks change is another at another time. Its name alone where this browser does
 * not know it.
 */
export function zoneText(timeZone: string, instant: number, locale: string): string {
  return withOffset(timeZone, offsetAt(timeZone, instant, locale));
}

/** `slot` on the clock of `on`, with its zone. */
export function slotText({ start, end }: OpenSlot, on: DisplayContext): string {
  const { locale, timeZone } = on;
  const before = offsetAt(timeZone, start, locale);
  const after = offsetAt(timeZone, end, locale);
  const changes = before !== after;
  const day = dateOfInstant(start, timeZone);
  const last = dateOfInstant(end, timeZone);
  const until = withOffset(displayTime(end, on), changes ? after : undefined);
  return m.book_slot_in({
    slot: m.book_slot({
      day: displayDayLong(day, locale),
      from: withOffset(displayTime(start, on), changes ? before : undefined),
      to:
        last === day ? until : m.book_day_time({ day: displayDayLong(last, locale), time: until }),
    }),
    zone: changes ? timeZone : withOffset(timeZone, before),
  });
}

/**
 * When each of `slots`, which start on one day of the clock of `on`, starts, by
 * its start: the time, and how far it is from UTC where two of them start at the
 * same one, in the hour that the clocks go through twice.
 */
export function startTexts(
  slots: readonly OpenSlot[],
  on: DisplayContext,
): ReadonlyMap<number, string> {
  const times = slots.map(({ start }) => displayTime(start, on));
  const twice = new Set(times.filter((time, at) => times.indexOf(time) !== at));
  return new Map(
    slots.map(({ start }, at) => {
      const time = times[at] ?? '';
      const offset = twice.has(time) ? offsetAt(on.timeZone, start, on.locale) : undefined;
      return [start, withOffset(time, offset)];
    }),
  );
}
