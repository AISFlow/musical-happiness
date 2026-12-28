/** The days of a trip as a timeline: chronological, with only the ways that were worked out. */
import { describe, expect, it } from 'vitest';

import { placeAgain, placeName, tripTimeline } from '../../src/lib/logic/trip-timeline.ts';
import type { TripDaySummary, TripNotePlace } from '../../src/lib/logic/trip-wire.ts';

import { daySummaryOf, notePlace } from './support/trip-fixtures.ts';

const day = (noteId: string, places: TripNotePlace[], dayDate?: string): TripDaySummary =>
  daySummaryOf(noteId, places, dayDate);

/** The stops of the first day of `places` as `time name`, `+` before one that has its way. */
function told(places: TripNotePlace[]): string[] {
  const [first] = tripTimeline(places, [day('a', places)]);
  return (first?.stops ?? []).map(
    ({ place, leg }) => `${leg ? '+' : ''}${place.time ?? ''} ${place.label}`,
  );
}

describe('the stops of a day', () => {
  it.each([
    ['in order, each with the way to it', ['09:00', '10:30', '18:00'], [1, 2, 3], [2, 3]],
    [
      'by their times, though the note has them otherwise',
      ['18:00', '09:00', null],
      [2, 3, 1],
      [3],
    ],
    ['as written, where none has a time', [null, null, null], [1, 2, 3], [2, 3]],
    ['one without a time after the one it follows', ['12:00', null, '08:00'], [3, 1, 2], [2]],
  ])('are %s', (_what, times, order, withWay) => {
    const places = times.map((time, at) => notePlace('a', at + 1, { time, label: `P${at + 1}` }));
    const expected = order.map(
      (ordinal) => `${withWay.includes(ordinal) ? '+' : ''}${times[ordinal - 1] ?? ''} P${ordinal}`,
    );
    expect(told(places)).toEqual(expected);
    // Its sums are of the ways it shows, of a km and ten minutes each.
    const [first] = tripTimeline(places, [day('a', places)]);
    expect([first?.distanceKm, first?.minutes]).toEqual([withWay.length, withWay.length * 10]);
  });
});

describe('the days', () => {
  const places = [notePlace('a', 1), notePlace('b', 1), notePlace('b', 2)];
  const days = [day('b', places, '2031-05-02'), day('a', places, '2031-05-01'), day('c', [])];

  it('are by their dates, one without a date where it was, each with its own stops', () => {
    // `c` has no date and follows the first of May in the trip: it stays after it.
    const all = tripTimeline(places, days);
    expect(all.map((one) => [one.noteId, one.stops.map((stop) => stop.id)])).toEqual([
      ['a', ['a:1']],
      ['c', []],
      ['b', ['b:1', 'b:2']],
    ]);
  });

  it('are one alone where a note is given', () => {
    expect(tripTimeline(places, days, 'b').map((one) => one.noteId)).toEqual(['b']);
  });
});

describe('a place chosen, as its note changes', () => {
  const chosen = notePlace('a', 2, { lat: 10, lng: 20, time: '18:00', label: 'Hotel ' });
  it.each([
    [
      'moved by another named before it',
      [
        ['a', 1, 1],
        ['a', 3, 10],
      ],
      'a:3',
    ],
    [
      'of two at one spot, the nearer in number',
      [
        ['a', 1, 10],
        ['a', 6, 10],
      ],
      'a:1',
    ],
    [
      'of two at one spot, that of its time and name, though farther in number',
      [
        ['a', 2, 10, '08:00'],
        ['a', 5, 10, '18:00', 'Hotel'],
        ['a', 3, 10, '18:00', 'Bar'],
      ],
      'a:5',
    ],
    [
      'gone from its note',
      [
        ['a', 2, 1],
        ['b', 2, 10],
      ],
      undefined,
    ],
  ] as const)('%s', (_what, now, found) => {
    const places = now.map(([note, ordinal, lat, time, label = '']) =>
      notePlace(note, ordinal, { lat, lng: 20, time, label }),
    );
    const again = placeAgain(places, chosen);
    expect(again && `${again.noteId}:${String(again.ordinal)}`).toBe(found);
  });
});

it('a place without a name is called by where it is', () => {
  expect(placeName({ label: ' ', lat: 33.4588, lng: 126.9425 })).toBe('33.45880, 126.94250');
});
