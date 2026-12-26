/**
 * The invite of a slot booked, as RFC 5545 has a file: lines of at most 75
 * octets that end in CRLF, texts escaped, moments in UTC, and the same `UID`
 * however often it is saved.
 */
import { describe, expect, it } from 'vitest';

import { bookingInvite, type BookingInvite } from '$lib/logic/booking-invite.ts';

const NOW = Date.UTC(2026, 11, 1, 3, 4, 5);
const BOOKED: BookingInvite = {
  id: '0198f2c4-0000-7000-8000-000000000001',
  title: 'Office hours',
  description: 'Bring your draft.',
  start: Date.UTC(2026, 11, 14, 1),
  end: Date.UTC(2026, 11, 14, 1, 30),
};

/** The file read back: its lines unfolded, each fold a CRLF and one space. */
const unfolded = (file: string): string[] => file.replaceAll('\r\n ', '').split('\r\n');

describe('the invite of a slot booked', () => {
  it('is one event, whole', () => {
    expect(bookingInvite(BOOKED, NOW)).toBe(
      [
        'BEGIN:VCALENDAR',
        'VERSION:2.0',
        'PRODID:-//FVOCI//FVOCI//EN',
        'CALSCALE:GREGORIAN',
        'METHOD:PUBLISH',
        'BEGIN:VEVENT',
        'UID:0198f2c4-0000-7000-8000-000000000001@fvoci',
        'DTSTAMP:20261201T030405Z',
        'DTSTART:20261214T010000Z',
        'DTEND:20261214T013000Z',
        'SUMMARY:Office hours',
        'DESCRIPTION:Bring your draft.',
        'STATUS:CONFIRMED',
        'END:VEVENT',
        'END:VCALENDAR',
        '',
      ].join('\r\n'),
    );
  });

  it('is of the same booking whenever it is saved', () => {
    const uid = (now: number) =>
      unfolded(bookingInvite(BOOKED, now)).find((line) => line.startsWith('UID:'));
    expect(uid(NOW)).toBe(uid(NOW + 86_400_000));
  });

  it('escapes what a text of iCalendar may not hold, and leaves out an empty description', () => {
    const lines = unfolded(
      bookingInvite(
        { ...BOOKED, title: 'A; b, c\\d', description: 'one\r\ntwo\nthree\rEND:VEVENT\u0007' },
        NOW,
      ),
    );
    expect(lines).toContain(String.raw`SUMMARY:A\; b\, c\\d`);
    expect(lines).toContain(String.raw`DESCRIPTION:one\ntwo\nthree\nEND:VEVENT`);
    expect(lines.filter((line) => line === 'END:VEVENT')).toHaveLength(1);
    const bare = bookingInvite({ ...BOOKED, description: '' }, NOW);
    expect(bare).not.toContain('DESCRIPTION');
  });

  it('folds a line longer than 75 octets, never inside a character', () => {
    const title = '연구실 면담 🗓️ '.repeat(12).trim();
    const file = bookingInvite({ ...BOOKED, title }, NOW);
    const encoder = new TextEncoder();
    const lines = file.split('\r\n');
    for (const line of lines) expect(encoder.encode(line).length).toBeLessThanOrEqual(75);
    expect(lines.some((line) => line.startsWith(' '))).toBe(true);
    expect(file.replaceAll('\r\n', '')).not.toMatch(/[\r\n]/);
    expect(unfolded(file)).toContain(`SUMMARY:${title}`);
  });
});
