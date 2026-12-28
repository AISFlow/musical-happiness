/** A whole trip as an iCalendar file: its span, its days, and its stops at their own clocks. */
import { describe, expect, it } from 'vitest';

import { tripIcs, type TripCalendar } from '../../src/lib/logic/trip-ics.ts';
import { tripTimeline } from '../../src/lib/logic/trip-timeline.ts';
import type { TripNotePlace } from '../../src/lib/logic/trip-wire.ts';

import { daySummaryOf, notePlace } from './support/trip-fixtures.ts';

const NOW = Date.UTC(2031, 3, 1, 2, 3, 4);

function calendar(places: TripNotePlace[], given: Partial<TripCalendar> = {}, date = '2031-05-01') {
  const days = tripTimeline(places, [daySummaryOf('d1', places, date)]);
  const nameOf = (): string => 'Day 1';
  return tripIcs({ tripId: 't1', title: 'Coast, spring', days, nameOf, ...given }, NOW);
}
/** The lines of the file unfolded, of its stops alone. */
const stopLines = (places: TripNotePlace[]): string[] =>
  (calendar(places)?.replaceAll('\r\n ', '').split('BEGIN:VEVENT').slice(2) ?? []).flatMap((one) =>
    one.split('\r\n'),
  );
const times = (places: TripNotePlace[]): string[] =>
  stopLines(places).filter((line) => /^DT(START|END)/.test(line));

it('writes the trip, its day and its stop, each with an identifier that stays', () => {
  const places = [
    notePlace('d1', 1, {
      time: '09:00',
      label: 'Harbor; pier\n2',
      lat: 33.4588,
      lng: -126.9425,
      url: 'https://maps.example/a,b',
    }),
    notePlace('d1', 2, { label: 'Market' }),
  ];
  expect(
    calendar(places, { startDate: '2031-05-01', endDate: '2031-05-03' })?.split('\r\n'),
  ).toEqual([
    'BEGIN:VCALENDAR',
    'VERSION:2.0',
    'PRODID:-//FVOCI//trip//EN',
    'CALSCALE:GREGORIAN',
    'X-WR-CALNAME:Coast\\, spring',
    'BEGIN:VEVENT',
    'DTSTAMP:20310401T020304Z',
    'UID:trip-t1@fvoci',
    'DTSTART;VALUE=DATE:20310501',
    'DTEND;VALUE=DATE:20310504',
    'TRANSP:TRANSPARENT',
    'SUMMARY:Coast\\, spring',
    'END:VEVENT',
    'BEGIN:VEVENT',
    'DTSTAMP:20310401T020304Z',
    'UID:trip-note-d1@fvoci',
    'DTSTART;VALUE=DATE:20310501',
    'DTEND;VALUE=DATE:20310502',
    'TRANSP:TRANSPARENT',
    'SUMMARY:Coast\\, spring · Day 1',
    'DESCRIPTION:09:00 Harbor\\; pier\\n2\\nMarket',
    'END:VEVENT',
    'BEGIN:VEVENT',
    'DTSTAMP:20310401T020304Z',
    'UID:trip-place-d1-1@fvoci',
    'DTSTART:20310501T090000',
    'DTEND:20310501T100000',
    'SUMMARY:Harbor\\; pier\\n2',
    'LOCATION:Harbor\\; pier\\n2',
    'GEO:33.458800;-126.942500',
    'URL:https://maps.example/a,b',
    'END:VEVENT',
    'END:VCALENDAR',
    '',
  ]);
});

it('folds a long line at 75 octets, never inside a character', () => {
  const text = calendar([notePlace('d1', 1, { time: '09:00', label: '제주항 '.repeat(30) })]) ?? '';
  const sizes = text.split('\r\n').map((line) => new TextEncoder().encode(line).length);
  expect(Math.max(...sizes)).toBeLessThanOrEqual(75);
  expect(text).not.toContain('\uFFFD');
  expect(text.replaceAll('\r\n ', '')).toContain(`SUMMARY:${'제주항 '.repeat(30).trim()}`);
});

describe('a stop', () => {
  const at = (...all: string[]): TripNotePlace[] =>
    all.map((time, index) => notePlace('d1', index + 1, { time }));

  it.each([
    ['lasts an hour', at('09:00'), ['20310501T090000', '20310501T100000']],
    [
      'ends as a later one begins, not as one beside it does',
      at('09:00', '09:00', '09:20'),
      ['20310501T090000', '20310501T092000', '20310501T090000', '20310501T092000'].concat([
        '20310501T092000',
        '20310501T102000',
      ]),
    ],
    ['ends the day after, late at night', at('23:30'), ['20310501T233000', '20310502T003000']],
    ['has no event of its own without a clock that is one', at('25:00', '9:00', ''), []],
  ])('%s', (_what, places, expected) => {
    expect(times(places).map((line) => line.replace(/^DT\w+:/, ''))).toEqual(expected);
  });

  it.each(['javascript:alert(1)', 'data:text/html,x', 'file:///etc/hosts', 'nonsense', null])(
    'has no link that is none of the web: %s',
    (url) => {
      const lines = stopLines([notePlace('d1', 1, { time: '09:00', url })]);
      expect(lines.filter((line) => line.startsWith('URL'))).toEqual([]);
      expect(lines).toContain('GEO:1.000000;2.000000');
    },
  );
});

it('tells how long an event takes where its end would be in a year of five digits', () => {
  const dates = { startDate: '9999-12-30', endDate: '9999-12-31' };
  const late = [notePlace('d1', 1, { time: '22:00' }), notePlace('d1', 2, { time: '23:30' })];
  expect(calendar(late, dates, '9999-12-31')?.match(/^(DTEND|DURATION).*$/gm)).toEqual([
    'DURATION:P2D',
    'DURATION:P1D',
    'DTEND:99991231T230000',
    'DURATION:PT60M',
  ]);
});

it('is no file where nothing has a date, and the trip’s days alone where its notes have none', () => {
  const place = notePlace('d1', 1, { time: '09:00' });
  for (const date of ['', '2031-02-30']) expect(calendar([place], {}, date)).toBeUndefined();
  const span = calendar([place], { startDate: '2031-05-03' }, '') ?? '';
  expect(span.match(/BEGIN:VEVENT/g)).toHaveLength(1);
  expect(span).toContain('DTEND;VALUE=DATE:20310504');
});
