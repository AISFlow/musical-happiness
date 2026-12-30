/** The clocks of a booking page, and the slots booked through it as their host saves them. */
import { describe, expect, it } from 'vitest';

import {
  bookedCalendar,
  bookedCsv,
  isOf,
  SLOT_FILTERS,
  slotsWith,
} from '$lib/features/booking/booked-slots.ts';
import { daysOnClocks, zonesToChoose } from '$lib/features/booking/booking-zones.ts';
import type { BookedSlot } from '$lib/state/booking-types.ts';

const HOUR = 3_600_000;
/** 10:00 in Seoul on Monday 14 December, 20:00 the day before in New York. */
const FIRST = Date.UTC(2026, 11, 14, 1);
const on = (timeZone: string) => ({ locale: 'en', timeZone, hourCycle: 'h23' as const });
const half = (start: number) => ({ start, end: start + HOUR / 2 });

describe('the zones to choose from', () => {
  it('have the guest’s and the host’s first, and every other once', () => {
    const { common, others } = zonesToChoose(
      ['America/New_York', 'Asia/Kathmandu', 'Mars/Olympus'],
      'Africa/Lagos',
      FIRST,
      'en',
    );
    expect(common.slice(0, 2)).toEqual([
      { zone: 'America/New_York', text: 'America/New_York (GMT-5)' },
      { zone: 'Asia/Kathmandu', text: 'Asia/Kathmandu (GMT+5:45)' },
    ]);
    const all = [...common.map(({ zone }) => zone), ...others];
    expect(new Set(all).size).toBe(all.length);
    expect(all).toEqual(expect.arrayContaining(['UTC', 'Asia/Seoul', 'Africa/Lagos']));
    expect(all).not.toContain('Mars/Olympus');
  });

  it.each([
    ['Asia/Calcutta', 'Asia/Kolkata'],
    ['Asia/Kolkata', 'Asia/Calcutta'],
    ['Asia/Kathmandu', 'Asia/Katmandu'],
  ])('have one of two names once, as it was picked: %s', (picked, other) => {
    const { common, others } = zonesToChoose(['Asia/Seoul'], picked, FIRST, 'en');
    const all = [...common.map(({ zone }) => zone), ...others];
    expect(all.filter((zone) => zone === picked || zone === other)).toEqual([picked]);
  });
});

describe('the free slots on two clocks', () => {
  const told = (guest: string, host: string, starts: number[]) =>
    daysOnClocks(starts.map(half), on(guest), host).map(({ day, slots }) => [
      day,
      ...slots.map((slot) => [slot.guest, slot.host]),
    ]);

  it('are by the guest’s day, with the host’s where that is another', () => {
    expect(told('America/New_York', 'Asia/Seoul', [FIRST, FIRST + 5 * HOUR])).toEqual([
      ['2026-12-13', ['20:00', 'Mon, 10:00']],
      ['2026-12-14', ['01:00', '15:00']],
    ]);
  });

  it('are on one clock where the zones are the same, or the host’s is unknown', () => {
    expect(told('Asia/Seoul', 'Asia/Seoul', [FIRST])).toEqual([
      ['2026-12-14', ['10:00', undefined]],
    ]);
    expect(told('Asia/Kolkata', 'Asia/Calcutta', [FIRST])).toEqual([
      ['2026-12-14', ['06:30', undefined]],
    ]);
    expect(told('UTC', 'Mars/Olympus', [FIRST])).toEqual([['2026-12-14', ['01:00', undefined]]]);
  });

  it('tell the hour that comes twice apart on the host’s clock too', () => {
    // New York goes back from 02:00 to 01:00 at 06:00 UTC on 7 November 2027.
    const back = Date.UTC(2027, 10, 7, 6);
    expect(told('UTC', 'America/New_York', [back - HOUR, back])).toEqual([
      ['2027-11-07', ['05:00', '01:00 (GMT-4)'], ['06:00', '01:00 (GMT-5)']],
    ]);
    // In Guatemala the one is before midnight and the other after.
    expect(told('America/Guatemala', 'America/New_York', [back - HOUR, back])).toEqual([
      ['2027-11-06', ['23:00', 'Sun, 01:00 (GMT-4)']],
      ['2027-11-07', ['00:00', '01:00 (GMT-5)']],
    ]);
  });
});

describe('the slots booked', () => {
  const booked = (id: string, more: Partial<BookedSlot>): BookedSlot => ({
    id,
    pageId: 'p1',
    slotStart: FIRST,
    slotEnd: FIRST + HOUR / 2,
    guestName: 'Ada',
    guestEmail: 'ada@example.com',
    note: '',
    cardId: 'c1',
    status: 'booked',
    createdAt: 1,
    ...more,
  });
  const ADA = booked('s1', { note: '=1+1, "please"\nThesis' });
  const HANEUL = booked('s2', { guestName: '김하늘', guestEmail: 'sky@example.com' });
  const GONE = booked('s3', { status: 'cancelled' });

  it('stand as one of the three until they end or are cancelled', () => {
    const standing = (slot: BookedSlot, now: number) =>
      SLOT_FILTERS.filter((filter) => isOf(filter, slot, now));
    expect(standing(ADA, ADA.slotEnd - 1)).toEqual(['upcoming', 'all']);
    expect(standing(ADA, ADA.slotEnd)).toEqual(['past', 'all']);
    expect(standing(GONE, FIRST - HOUR)).toEqual(['cancelled', 'all']);
  });

  it.each([
    ['THESIS', ['s1']],
    ['하늘', ['s2']],
    ['ada@', ['s1', 's3']],
    [' ', ['s1', 's2', 's3']],
    ['nobody', []],
  ])('are found by who booked them and their note: %j', (query, found) => {
    expect(slotsWith([ADA, HANEUL, GONE], query).map(({ id }) => id)).toEqual(found);
  });

  it('are a table on the host’s clock, in which no text runs as a formula', () => {
    const when =
      '"2026-12-14 10:00","2026-12-14 10:30","Asia/Seoul",' +
      '"2026-12-14T01:00:00Z","2026-12-14T01:30:00Z"';
    expect(bookedCsv([ADA, GONE], on('Asia/Seoul'))).toBe(
      [
        '\uFEFF"Start","End","Time zone","Start (UTC)","End (UTC)","Name","Email","Note","Status"',
        `${when},"Ada","ada@example.com","'=1+1, ""please""\nThesis","Booked"`,
        `${when},"Ada","ada@example.com",,"Cancelled"`,
        '',
      ].join('\r\n'),
    );
  });

  it('end after they start in the table, also where the clocks go back within one', () => {
    const slotStart = Date.UTC(2027, 10, 7, 5, 30);
    const back = booked('s4', { slotStart, slotEnd: slotStart + HOUR / 2 });
    expect(bookedCsv([back], on('America/New_York'))).toContain(
      '"2027-11-07 01:30","2027-11-07 01:00","America/New_York",' +
        '"2027-11-07T05:30:00Z","2027-11-07T06:00:00Z"',
    );
  });

  it('are a calendar with an event each, a cancelled one said to be', () => {
    const file = bookedCalendar('Office hours; week 1', [ADA, GONE], FIRST - HOUR);
    for (const line of file.split('\r\n')) {
      expect(new TextEncoder().encode(line).length).toBeLessThanOrEqual(75);
    }
    const lines = file.replaceAll('\r\n ', '').split('\r\n');
    expect(lines.slice(4, 14)).toEqual([
      String.raw`X-WR-CALNAME:Office hours\; week 1`,
      'BEGIN:VEVENT',
      'UID:s1@fvoci',
      'DTSTAMP:20261214T000000Z',
      'DTSTART:20261214T010000Z',
      'DTEND:20261214T013000Z',
      String.raw`SUMMARY:Office hours\; week 1 · Ada`,
      String.raw`DESCRIPTION:ada@example.com\n\n=1+1\, "please"\nThesis`,
      'STATUS:CONFIRMED',
      'END:VEVENT',
    ]);
    const end = ['SEQUENCE:1', 'STATUS:CANCELLED', 'END:VEVENT', 'END:VCALENDAR', ''];
    expect(lines.slice(-5)).toEqual(end);
  });
});
