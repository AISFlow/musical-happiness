/**
 * The clocks a booking page is read on: the zones to choose from, those most looked for
 * first, and the free slots by day on the guest's clock, each with the host's beside it
 * where the two are in other zones.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { dateOfInstant, type CalendarDate } from '$lib/logic/dates.ts';
import { displayWeekday, type DisplayContext } from '$lib/logic/format.ts';
import type { OpenSlot } from '$lib/state/booking-types.ts';

import { slotText, startTexts, zoneText } from './booking-clock.ts';
import { isKnownZone, slotsByDay, zoneChoices } from './booking-slots.ts';

/** A zone of each clock many people live by, from the west to the east. */
const COMMON_ZONES = [
  'Pacific/Honolulu',
  'America/Los_Angeles',
  'America/Denver',
  'America/Chicago',
  'America/New_York',
  'America/Sao_Paulo',
  'UTC',
  'Europe/London',
  'Europe/Paris',
  'Africa/Cairo',
  'Europe/Istanbul',
  'Asia/Dubai',
  'Asia/Kolkata',
  'Asia/Bangkok',
  'Asia/Singapore',
  'Asia/Shanghai',
  'Asia/Tokyo',
  'Asia/Seoul',
  'Australia/Sydney',
  'Pacific/Auckland',
] as const;

export interface ZoneChoices {
  /** The guest's own zone, the host's, then the common ones, each with its distance from UTC. */
  readonly common: readonly { readonly zone: string; readonly text: string }[];
  /** Every other zone this browser knows, by name. */
  readonly others: readonly string[];
}

/** What of `Temporal` tells zones apart: the compiler's library has no types of it. */
interface Moment {
  toZonedDateTimeISO: (timeZone: string) => { equals: (other: unknown) => boolean };
}
const moment = (
  globalThis as { Temporal?: { Instant: { fromEpochMilliseconds: (at: number) => Moment } } }
).Temporal?.Instant.fromEpochMilliseconds(0);

const resolved = new Map<string, string>();
/**
 * The name this browser has for the zone given; each asked for once, as asking is slow. The
 * device's own zone, which lib/regional.ts alone reads, is not asked for.
 */
function resolvedName(timeZone: string): string {
  const known = resolved.get(timeZone);
  if (known !== undefined) return known;
  const { timeZone: name } = new Intl.DateTimeFormat('en', { timeZone }).resolvedOptions();
  resolved.set(timeZone, name);
  return name;
}

/**
 * Whether two names are of one zone, as `Asia/Calcutta` and `Asia/Kolkata` are. A browser
 * that has `Temporal` may give each back as it is (Safari does), and compares them there;
 * one that has not gives one name for both.
 */
function isSameZone(one: string, other: string): boolean {
  if (one === other) return true;
  try {
    return moment
      ? moment.toZonedDateTimeISO(one).equals(moment.toZonedDateTimeISO(other))
      : resolvedName(one) === resolvedName(other);
  } catch {
    // One that this browser does not know is not known to be another.
    return false;
  }
}

/**
 * The zones to choose from: `own` (the guest's and the host's) and the common ones, told as
 * they are at `instant`, then the rest, `picked` with them whatever it is. One this browser
 * cannot tell the time in is none, and one of two names is there once: as it was picked, or
 * else by the first of them.
 */
export function zonesToChoose(
  own: readonly string[],
  picked: string,
  instant: number,
  locale: string,
): ZoneChoices {
  const common: string[] = [];
  for (const name of [...own, ...COMMON_ZONES]) {
    const zone = isSameZone(name, picked) ? picked : name;
    if (isKnownZone(zone) && !common.some((one) => isSameZone(one, zone))) common.push(zone);
  }
  // The browser lists a zone once, so only a name that it does not list can be another's.
  const listed = zoneChoices();
  const unlisted = [...common, picked].filter((zone) => !listed.includes(zone));
  return {
    common: common.map((zone) => ({ zone, text: zoneText(zone, instant, locale) })),
    others: zoneChoices(picked).filter(
      (zone) =>
        !common.includes(zone) &&
        (zone === picked || !unlisted.some((one) => isSameZone(one, zone))),
    ),
  };
}

/** The clock of the host, in `hostZone`; none where it is the guest's, or one not known here. */
const hostClock = (guest: DisplayContext, hostZone: string): DisplayContext | undefined =>
  isSameZone(hostZone, guest.timeZone) || !isKnownZone(hostZone)
    ? undefined
    : { ...guest, timeZone: hostZone };

/** A slot on the clock of the host; nothing where that is the clock the `guest` reads. */
export function hostText(
  slot: OpenSlot,
  guest: DisplayContext,
  hostZone: string,
): string | undefined {
  const host = hostClock(guest, hostZone);
  return host && m.book_host_time({ slot: slotText(slot, host) });
}

/** A free slot as its button tells it. */
export interface SlotOnClocks {
  readonly slot: OpenSlot;
  /** When it starts on the guest's clock. */
  readonly guest: string;
  /** On the host's, with the day where that is another; nothing where the zones are the same. */
  readonly host: string | undefined;
}

/** The free slots of a day of the guest's. */
export interface DayOfSlots {
  readonly day: CalendarDate;
  readonly slots: readonly SlotOnClocks[];
}

/** The slots by the day they start on for the `guest`, with the host's clock, of `hostZone`. */
export function daysOnClocks(
  slots: readonly OpenSlot[],
  guest: DisplayContext,
  hostZone: string,
): DayOfSlots[] {
  const host = hostClock(guest, hostZone);
  // By the host's own days: the hour that comes twice there may be on two days of the guest's.
  const hostStarts = new Map(
    host && slotsByDay(slots, hostZone).flatMap(({ slots: ofDay }) => [...startTexts(ofDay, host)]),
  );
  return slotsByDay(slots, guest.timeZone).map(({ day, slots: ofDay }) => {
    const guestStarts = startTexts(ofDay, guest);
    const hostStart = ({ start }: OpenSlot): string | undefined => {
      const time = hostStarts.get(start);
      const on = dateOfInstant(start, hostZone);
      if (time === undefined || on === day) return time;
      return m.book_day_time({ day: displayWeekday(on, guest.locale), time });
    };
    return {
      day,
      slots: ofDay.map((slot) => ({
        slot,
        guest: guestStarts.get(slot.start) ?? '',
        host: host && hostStart(slot),
      })),
    };
  });
}
