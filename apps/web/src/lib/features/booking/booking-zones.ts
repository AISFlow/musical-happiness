/**
 * The clocks a booking page is read on: the zones to choose from, those most looked for
 * first, and the free slots by day on the guest's clock, each with the host's beside it
 * where the two are in other zones.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { dateOfInstant, type CalendarDate } from '$lib/logic/dates.ts';
import { displayWeekday, type DisplayContext } from '$lib/logic/format.ts';
import type { OpenSlot } from '$lib/state/booking-types.ts';

import { startTexts, zoneText } from './booking-clock.ts';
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

/**
 * The zones to choose from: `own` (the guest's and the host's) and the common ones, told as
 * they are at `instant`, then the rest, `picked` with them whatever it is. One this browser
 * cannot tell the time in is none.
 */
export function zonesToChoose(
  own: readonly string[],
  picked: string,
  instant: number,
  locale: string,
): ZoneChoices {
  const common = [...new Set([...own, ...COMMON_ZONES])].filter(isKnownZone);
  return {
    common: common.map((zone) => ({ zone, text: zoneText(zone, instant, locale) })),
    others: zoneChoices(picked).filter((zone) => !common.includes(zone)),
  };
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
  const host =
    hostZone !== guest.timeZone && isKnownZone(hostZone)
      ? { ...guest, timeZone: hostZone }
      : undefined;
  return slotsByDay(slots, guest.timeZone).map(({ day, slots: ofDay }) => {
    const guestStarts = startTexts(ofDay, guest);
    const hostStarts = host && startTexts(ofDay, host);
    const hostText = ({ start }: OpenSlot): string | undefined => {
      const time = hostStarts?.get(start);
      const on = dateOfInstant(start, hostZone);
      if (time === undefined || on === day) return time;
      return m.book_day_time({ day: displayWeekday(on, guest.locale), time });
    };
    return {
      day,
      slots: ofDay.map((slot) => ({
        slot,
        guest: guestStarts.get(slot.start) ?? '',
        host: host && hostText(slot),
      })),
    };
  });
}
