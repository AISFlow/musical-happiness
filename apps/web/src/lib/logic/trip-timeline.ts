/**
 * What a day of a trip shows, made from its stops and the trip's bookings:
 * the flights, the pick-up and the return of a rental car and the passes at
 * their times among the stops, the checkout of a lodging at the top of its
 * day, and the lodging of the night at the bottom. Also the trip's sums for
 * the bar over its tabs (nights and days, distance, readiness).
 *
 * Bookings carry wall-clock times (`YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`), read
 * as text: never through `Date`, which would put them in a time zone.
 */
import { addDays, daysBetween } from './trip-days.ts';
import { currencyExponent } from './trip-settle.ts';
import type {
  TripBooking,
  TripDaySummary,
  TripPackingItem,
  TripSettings,
  TripStop,
  TripTask,
} from './trip-wire.ts';

export type DayItem =
  | { readonly kind: 'stop'; readonly stop: TripStop; readonly number: number }
  | {
      readonly kind: 'flight' | 'pickup' | 'return' | 'pass' | 'checkout';
      readonly booking: TripBooking;
      readonly at: string | undefined;
    }
  | { readonly kind: 'lodging'; readonly booking: TripBooking };

/** The day of a booking's time (`YYYY-MM-DD`), or undefined for none. */
export function dayOf(at: string): string | undefined {
  return /^\d{4}-\d\d-\d\d/.test(at) ? at.slice(0, 10) : undefined;
}

/** The clock of a booking's time (`HH:MM`), or undefined for a day alone. */
export function clockOf(at: string): string | undefined {
  return /^\d{4}-\d\d-\d\dT\d\d:\d\d/.test(at) ? at.slice(11, 16) : undefined;
}

/** The banners a booking puts on `day`, each with the clock it is at. */
function bannersOn(day: string, booking: TripBooking): DayItem[] {
  const starts = dayOf(booking.startAt) === day;
  const ends = dayOf(booking.endAt) === day;
  switch (booking.bookingKind) {
    case 'flight':
      return starts ? [{ kind: 'flight', booking, at: clockOf(booking.startAt) }] : [];
    case 'rental_car':
      return [
        ...(starts ? [{ kind: 'pickup', booking, at: clockOf(booking.startAt) } as const] : []),
        ...(ends ? [{ kind: 'return', booking, at: clockOf(booking.endAt) } as const] : []),
      ];
    case 'transit_or_pass':
      return starts ? [{ kind: 'pass', booking, at: clockOf(booking.startAt) }] : [];
    case 'lodging':
      return ends && !starts ? [{ kind: 'checkout', booking, at: clockOf(booking.endAt) }] : [];
  }
}

/** The lodging of the night that begins on `day`: checked in that day or before, out after. */
export function lodgingTonight(
  day: string,
  bookings: readonly TripBooking[],
): TripBooking | undefined {
  return bookings.find((booking) => {
    if (booking.bookingKind !== 'lodging') return false;
    const start = dayOf(booking.startAt);
    const end = dayOf(booking.endAt);
    return start !== undefined && start <= day && (end === undefined ? start === day : day < end);
  });
}

/**
 * The items of a day in order: checkouts first, then the stops and the timed
 * banners by their clocks (a banner without one before the stops), and the
 * lodging of the night last. Stops are numbered ① ② … in their order.
 */
export function dayItems(
  day: string,
  stops: readonly TripStop[],
  bookings: readonly TripBooking[],
): DayItem[] {
  const banners = bookings.flatMap((booking) => bannersOn(day, booking));
  const checkouts = banners.filter((item) => item.kind === 'checkout');
  const timed = banners.filter((item) => item.kind !== 'checkout');
  const ordered = stops
    .filter((stop) => stop.dayDate === day)
    .sort((a, b) => a.sortOrder - b.sortOrder || a.id.localeCompare(b.id));
  const items: DayItem[] = [...checkouts];
  const waiting = [...timed].sort((a, b) => clockKey(a).localeCompare(clockKey(b)));
  ordered.forEach((stop, index) => {
    const clock = stop.arriveTime ?? undefined;
    for (
      let next = waiting[0];
      next && (clockKey(next) === '' || (clock !== undefined && clockKey(next) <= clock));
      next = waiting[0]
    ) {
      items.push(next);
      waiting.shift();
    }
    items.push({ kind: 'stop', stop, number: index + 1 });
  });
  items.push(...waiting);
  const tonight = lodgingTonight(day, bookings);
  if (tonight) items.push({ kind: 'lodging', booking: tonight });
  return items;
}

/** A banner's clock for ordering: one without a clock goes first. */
function clockKey(item: DayItem): string {
  return item.kind === 'stop' || item.kind === 'lodging' ? '' : (item.at ?? '');
}

/** ①…⑳ for 1…20, the number itself past them. */
export function circled(number: number): string {
  return number >= 1 && number <= 20 ? String.fromCodePoint(0x2460 + number - 1) : String(number);
}

/** `5/1` of `2027-05-01`. */
export function shortDate(day: string): string {
  return `${String(Number(day.slice(5, 7)))}/${String(Number(day.slice(8, 10)))}`;
}

/** Nights and days of the trip: its dates where set, else its days with stops. */
export function nightsAndDays(
  settings: Pick<TripSettings, 'startDate' | 'endDate'>,
  days: readonly TripDaySummary[],
): { nights: number; days: number } {
  const { startDate, endDate } = settings;
  if (startDate && endDate && startDate <= endDate) {
    const count = Math.round((Date.parse(endDate) - Date.parse(startDate)) / 86_400_000) + 1;
    return { nights: count - 1, days: count };
  }
  if (days.length === 0) return { nights: 0, days: 0 };
  const first = days[0]?.dayDate ?? '';
  const last = days.at(-1)?.dayDate ?? first;
  const count = Math.round((Date.parse(last) - Date.parse(first)) / 86_400_000) + 1;
  return { nights: Math.max(0, count - 1), days: count };
}

/** The whole distance driven, walked, flown: the days' sums. */
export function totalKm(days: readonly TripDaySummary[]): number {
  return Math.round(days.reduce((sum, day) => sum + day.totalDistanceKm, 0));
}

/** How ready the trip is, 0–100: the tasks done and the things packed, of all of them. */
export function readiness(tasks: readonly TripTask[], packing: readonly TripPackingItem[]): number {
  const all = tasks.length + packing.length;
  if (all === 0) return 0;
  const done =
    tasks.filter((task) => task.done).length + packing.filter((item) => item.packed).length;
  return Math.round((done / all) * 100);
}

/** An amount in minor units, written in its currency for `locale`. */
export function formatMoney(minor: number, currency: string, locale: string): string {
  const exponent = currencyExponent(currency);
  const amount = minor / 10 ** exponent;
  try {
    return new Intl.NumberFormat(locale, {
      style: 'currency',
      currency: currency.toUpperCase(),
      maximumFractionDigits: exponent,
      minimumFractionDigits: exponent,
    }).format(amount);
  } catch {
    return `${amount.toFixed(exponent)} ${currency}`;
  }
}

/** Minor units from what a person typed (`12.5`, `12,000`), for `currency`; undefined for nonsense. */
export function parseMoney(text: string, currency: string): number | undefined {
  const cleaned = text.replace(/[\s,]/g, '');
  const exponent = currencyExponent(currency);
  if (!new RegExp(`^\\d+(\\.\\d{0,${String(exponent)}})?$`).test(cleaned)) return undefined;
  return Math.round(Number(cleaned) * 10 ** exponent);
}

/** The longest run of days a trip's dates fill in on their own; longer, only days with stops. */
const MAX_FILLED_DAYS = 62;

/**
 * The days of the plan, in order: every day from the trip's start to its end
 * where both are set (not more than two months), and every day with a stop.
 */
export function tripDayDates(
  settings: Pick<TripSettings, 'startDate' | 'endDate'>,
  stops: readonly Pick<TripStop, 'dayDate'>[],
): string[] {
  const dates = new Set(stops.map((stop) => stop.dayDate));
  const { startDate, endDate } = settings;
  if (
    startDate &&
    endDate &&
    (daysBetween(startDate, endDate) ?? -1) >= 0 &&
    (daysBetween(startDate, endDate) ?? 0) < MAX_FILLED_DAYS
  ) {
    for (let day = startDate; day <= endDate; day = addDays(day, 1)) dates.add(day);
  } else if (startDate) {
    dates.add(startDate);
  }
  return [...dates].sort();
}
