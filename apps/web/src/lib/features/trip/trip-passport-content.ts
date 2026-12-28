/**
 * A trip's passport in the reader's language (`logic/trip-passport.ts` writes it as a
 * file): the trip at a glance, who travels, the overview and the Plan B, the days with
 * their stops and notes, where they stay and what is attached, and the money. Each part is
 * left out where the trip has nothing of it, or where `limits` keep it back.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { parseCalendarDate } from '$lib/logic/dates.ts';
import { displayDayLong } from '$lib/logic/format.ts';
import { budgetUse } from '$lib/logic/trip-budget.ts';
import { categoryShares, formatShare } from '$lib/logic/trip-expense-summary.ts';
import {
  bodyFiles,
  noteLines,
  withinLimits,
  type Passport,
  type PassportLimits,
  type PassportPart,
  type PassportSection,
  type PassportStop,
} from '$lib/logic/trip-passport.ts';
import { formatMoney } from '$lib/logic/trip-settle.ts';
import {
  coordinatesOf,
  placeName,
  tripTimeline,
  type TimelineDay,
  type TimelineStop,
} from '$lib/logic/trip-timeline.ts';
import type { TripNote, TripTraveler } from '$lib/state/trip-types.ts';

import {
  categoryName,
  duration,
  km,
  modeName,
  noteName,
  shortDate,
  type TripShown,
} from './trip-format.ts';

export interface PassportInput {
  trip: TripShown;
  limits: PassportLimits;
  /** The names of the files attached, by their ids. */
  fileNames: ReadonlyMap<string, string>;
  /** The language of the words. */
  language: string;
  /** How dates and sums are written. */
  locale: string;
  /** The day it is made on, `YYYY-MM-DD`. */
  today: string;
}

/** A file attached in the trip, and what it is attached to. */
interface Attached {
  fileId: string;
  to: string;
}

const dayName = (trip: TripShown, note: TripNote): string =>
  noteName(note, trip.notes, trip.settings.startDate);

/** The files the notes and expenses of `trip` have, each once for what it is attached to. */
export function attachedFiles(trip: TripShown): Attached[] {
  return [
    ...trip.notes.flatMap((note) =>
      bodyFiles(note.body).map((fileId) => ({ fileId, to: dayName(trip, note) })),
    ),
    ...trip.expenses.flatMap((expense) =>
      expense.fileIds.map((fileId) => ({ fileId, to: expense.title })),
    ),
  ];
}

const list = (lines: readonly PassportPart[]): PassportPart[] =>
  lines.filter((part) => {
    if (part.kind === 'stops') return part.stops.length > 0;
    if (part.kind === 'lines') return part.lines.length > 0;
    return part.kind !== 'table' || part.rows.length > 0;
  });

function stopOf({ place, leg }: TimelineStop): PassportStop {
  const name = placeName(place);
  const where = coordinatesOf(place);
  return {
    number: place.ordinal,
    time: place.time ?? '',
    name,
    where: name === where && !place.url ? '' : where,
    url: place.url ?? undefined,
    leg: leg ? `${modeName(leg.mode)} · ${km(leg.distanceKm)} · ${duration(leg.minutes)}` : '',
  };
}

function travelersPart(travelers: readonly TripTraveler[]): PassportPart {
  const days = ({ activeFrom, activeUntil }: TripTraveler): string =>
    activeFrom || activeUntil
      ? `${activeFrom ? shortDate(activeFrom) : '…'} – ${activeUntil ? shortDate(activeUntil) : '…'}`
      : m.trip_whole_trip();
  const roles = travelers.some((one) => one.role);
  return {
    kind: 'table',
    heads: [
      m.trip_traveler_name(),
      ...(roles ? [m.trip_traveler_role()] : []),
      m.trip_passport_days(),
    ],
    rows: travelers.map((one) => [one.name, ...(roles ? [one.role] : []), days(one)]),
  };
}

function daySections(
  { trip, locale }: PassportInput,
  days: readonly TimelineDay[],
  nameOf: (userId: string) => string | undefined,
): PassportSection[] {
  return days.flatMap((day) => {
    const note = trip.notes.find((one) => one.id === day.noteId);
    if (!note) return [];
    const date = day.dayDate ? parseCalendarDate(day.dayDate) : undefined;
    const places = day.stops.map((stop) => stop.place);
    return {
      level: 3,
      heading: dayName(trip, note),
      aside: [
        date ? displayDayLong(date, locale) : '',
        day.distanceKm > 0 ? `${km(day.distanceKm)} · ${duration(day.minutes)}` : '',
      ]
        .filter(Boolean)
        .join(' · '),
      parts: list([
        { kind: 'stops', stops: day.stops.map(stopOf) },
        { kind: 'lines', lines: noteLines(note.body, nameOf, places) },
      ]),
    };
  });
}

/** Where they stay: the places of the overview and what was paid for; and every file attached. */
function lodgingParts({ trip, fileNames, locale }: PassportInput): PassportPart[] {
  const places = trip.extractedPlaces.filter((place) => place.sectionKind === 'overview');
  return list([
    { kind: 'stops', stops: places.map((place) => stopOf({ id: '', place })) },
    {
      kind: 'table',
      heads: [m.trip_cat_lodging(), m.trip_expense_day(), m.trip_amount(), m.trip_note()],
      rows: trip.expenses
        .filter((one) => one.category === 'lodging')
        .map((one) => [
          one.title,
          shortDate(one.expenseDate),
          formatMoney(one.amountMinor, one.currency, locale),
          one.notes,
        ]),
    },
    {
      kind: 'table',
      heads: [m.trip_voucher(), m.trip_passport_attached_to()],
      rows: attachedFiles(trip).map(({ fileId, to }) => [
        fileNames.get(fileId) ?? m.trip_voucher(),
        to,
      ]),
    },
  ]);
}

function moneyParts({ trip, locale }: PassportInput): PassportPart[] {
  const { settlement } = trip;
  if (!settlement) return [];
  const money = (minor: number): string => formatMoney(minor, settlement.homeCurrency, locale);
  const use = budgetUse(settlement);
  const left = settlement.unassignedExpenseIds.length;
  return list([
    { kind: 'text', text: m.trip_settle_total({ amount: money(settlement.totalHomeMinor) }) },
    ...(use
      ? [
          {
            kind: 'text' as const,
            text:
              use.leftMinor < 0
                ? m.trip_budget_over({
                    budget: money(use.budgetMinor),
                    amount: money(-use.leftMinor),
                  })
                : m.trip_budget_left({
                    budget: money(use.budgetMinor),
                    amount: money(use.leftMinor),
                  }),
          },
        ]
      : []),
    ...(settlement.unmappedCurrencies.length > 0
      ? [
          {
            kind: 'text' as const,
            text: m.trip_spend_unmapped({ currencies: settlement.unmappedCurrencies.join(', ') }),
          },
        ]
      : []),
    ...(left > 0
      ? [
          {
            kind: 'text' as const,
            text: m.trip_unassigned({ count: left, amount: money(settlement.unassignedHomeMinor) }),
          },
        ]
      : []),
    {
      kind: 'table',
      heads: [m.trip_category(), m.trip_amount(), '%'],
      rows: categoryShares(settlement.totalsByCategory).map((one) => [
        categoryName(one.category),
        money(one.homeMinor),
        formatShare(one.share, locale),
      ]),
    },
    {
      kind: 'table',
      heads: [m.trip_traveler_name(), m.trip_paid(), m.trip_owed(), m.trip_net()],
      rows: settlement.travelerBalances.map((one) => [
        one.travelerName,
        money(one.paidHomeMinor),
        money(one.owedHomeMinor),
        money(one.netHomeMinor),
      ]),
    },
    {
      kind: 'table',
      heads: [m.trip_transfers(), m.trip_amount()],
      rows: settlement.transfers.map((one) => [
        `${one.fromTravelerName} → ${one.toTravelerName}`,
        money(one.amountHomeMinor),
      ]),
    },
  ]);
}

/** The passport of a trip, with only what `limits` let out. */
export function tripPassport(given: PassportInput): Passport {
  const trip = withinLimits(given.trip, given.limits);
  const input = { ...given, trip };
  const { settings } = trip;
  // A link's answer says of no traveler and of no mention which user it is: they name nobody.
  const names = new Map(
    trip.travelers.flatMap((one) => (one.userId ? [[one.userId, one.name] as const] : [])),
  );
  const nameOf = (userId: string): string | undefined => names.get(userId);
  const days = tripTimeline(trip.extractedPlaces, trip.daySummaries);
  // As the trip's head has it: with the ways that the times of a day leave out of its stops.
  const total = trip.daySummaries.reduce((sum, day) => sum + day.distanceKm, 0);
  const asides = trip.notes.flatMap((note): PassportSection[] => {
    if (note.sectionKind === 'day') return [];
    const places = trip.extractedPlaces.filter((place) => place.noteId === note.id);
    const parts = list([
      {
        kind: 'stops',
        // The overview's places are with the lodgings.
        stops:
          note.sectionKind === 'plan_b' ? places.map((place) => stopOf({ id: '', place })) : [],
      },
      { kind: 'lines', lines: noteLines(note.body, nameOf, places) },
    ]);
    return parts.length > 0 ? [{ level: 3, heading: dayName(trip, note), parts }] : [];
  });
  const under = (heading: string, parts: PassportPart[]): PassportSection[] =>
    parts.length > 0 ? [{ level: 2, heading, parts }] : [];
  const group = (heading: string, inside: PassportSection[]): PassportSection[] =>
    inside.length > 0 ? [{ level: 2, heading, parts: [] }, ...inside] : [];
  return {
    language: given.language,
    title: trip.container.title || m.trip_untitled(),
    facts: [
      [
        m.trip_passport_dates(),
        [settings.startDate, settings.endDate].filter(Boolean).join(' – ') || m.trip_no_dates(),
      ],
      [m.trip_passport_distance(), km(total)],
      [m.trip_home_currency(), settings.homeCurrency],
      [m.trip_passport_made(), given.today],
    ],
    sections: [
      ...under(m.trip_travelers(), list([travelersPart(trip.travelers)])),
      ...group(m.trip_passport_overview(), asides),
      ...group(m.trip_passport_schedule(), daySections(input, days, nameOf)),
      ...under(m.trip_passport_lodging(), lodgingParts(input)),
      ...under(m.trip_passport_money(), moneyParts(input)),
    ],
  };
}
