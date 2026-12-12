/**
 * The name a note of a trip goes by in the reader's language, the same wherever it is
 * shown (the trip, the hub of today, a search): its title, or, for a day without one,
 * its day of the trip (`Day 3`, `3일차`). The name of an untitled day is not stored, so
 * a search finds the day by its body and not by this name.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { daysBetween, parseCalendarDate } from '$lib/logic/dates.ts';

/** Where a day of a trip stands: what a day without a title is named by. */
export interface TripDayOf {
  /** Its place among the trip's days in their order, from 1. */
  place: number;
  /** Its day (`2026-07-10`), if it has one. */
  date?: string | null | undefined;
  /** The trip's first day, if the trip has one. */
  tripStart?: string | null | undefined;
}

/**
 * The name of the note titled `title`, of the day `day` if it is one: its title; else
 * the day counted from the trip's first day when both have dates and it is not before
 * it, else its place among the trip's days; a note that is no day, `Untitled`.
 */
export function tripNoteName(title: string, day?: TripDayOf): string {
  if (title.trim()) return title;
  if (!day) return m.trip_untitled_note();
  const start = day.tripStart ? parseCalendarDate(day.tripStart) : undefined;
  const date = day.date ? parseCalendarDate(day.date) : undefined;
  const fromStart = start && date ? daysBetween(start, date) + 1 : 0;
  const number = fromStart >= 1 ? fromStart : day.place;
  return number >= 1 ? m.trip_day_name({ day: number }) : m.trip_untitled_note();
}
