/**
 * The places a trip note names, as the web app reads them while the note is
 * typed: the same as the server reads them (`contracts/trip-place-vectors.json`,
 * which `fvoci_model` holds to as well), and the way of a day between them.
 * Every name and place is made up or public.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { daySummary, notePlaces, tripPlaces } from '../../src/lib/logic/trip-places.ts';
import type { NotePlace, TripNote } from '../../src/lib/logic/trip-wire.ts';

interface Vector {
  name: string;
  body: unknown;
  places: NotePlace[];
}

const vectors = (
  JSON.parse(
    readFileSync(
      path.resolve(import.meta.dirname, '../../../../contracts/trip-place-vectors.json'),
      'utf8',
    ),
  ) as { cases: Vector[] }
).cases;

/** A place without its coordinates, to compare exactly; the coordinates to 1e-6 apart. */
function withoutCoordinates({ lat: _lat, lng: _lng, ...rest }: NotePlace): object {
  return rest;
}

function note(given: Partial<TripNote> & Pick<TripNote, 'id'>): TripNote {
  return {
    body: null,
    createdAt: 0,
    createdBy: 'u',
    modifiedBy: 'u',
    order: 'a',
    sectionKind: 'day',
    tasksDone: 0,
    tasksTotal: 0,
    title: 'Day 1',
    tripId: 't',
    updatedAt: 0,
    ...given,
  };
}

function line(text: string): object {
  return { type: 'paragraph', content: [{ type: 'text', text }] };
}

describe('the places of a note', () => {
  it.each(vectors.map((vector) => [vector.name, vector] as const))(
    'reads %s as the server does',
    (_name, vector) => {
      const read = notePlaces(vector.body);
      expect(read.map(withoutCoordinates)).toEqual(vector.places.map(withoutCoordinates));
      for (const [index, place] of read.entries()) {
        const expected = vector.places[index];
        expect(Math.abs(place.lat - (expected?.lat ?? Number.NaN))).toBeLessThan(1e-6);
        expect(Math.abs(place.lng - (expected?.lng ?? Number.NaN))).toBeLessThan(1e-6);
      }
    },
  );

  it('reads nothing of an empty body, or of one that is not a document', () => {
    expect(notePlaces(null)).toEqual([]);
    expect(notePlaces({ type: 'doc' })).toEqual([]);
  });
});

describe('the way of a day', () => {
  const body = {
    type: 'doc',
    content: [
      line('09:00 Harbor 37.5000, 127.0000'),
      line('Lookout 37.5050, 127.0050'),
      line('Island 33.4000, 126.5000'),
    ],
  };

  it('walks a short way, drives a longer one, and flies a far one', () => {
    const day = daySummary(note({ id: 'n', dayDate: '2031-05-01' }), notePlaces(body));
    expect(day.placeCount).toBe(3);
    expect(day.legs.map((leg) => leg.mode)).toEqual(['walk', 'drive']);
    expect(day.legs.map((leg) => [leg.fromOrdinal, leg.toOrdinal])).toEqual([
      [1, 2],
      [2, 3],
    ]);
    // The day's sum is rounded to a tenth of a kilometer.
    expect(day.distanceKm).toBeCloseTo(
      day.legs.reduce((sum, leg) => sum + leg.distanceKm, 0),
      1,
    );
  });

  it('puts the places of every note on the trip, each with its note and day', () => {
    const notes = [
      note({ id: 'o', sectionKind: 'overview', title: 'Overview', order: 'a' }),
      note({ id: 'd', dayDate: '2031-05-01', order: 'b', body }),
    ];
    const { places, days } = tripPlaces(notes);
    expect(places.map((place) => [place.noteId, place.dayDate, place.label])).toEqual([
      ['d', '2031-05-01', 'Harbor'],
      ['d', '2031-05-01', 'Lookout'],
      ['d', '2031-05-01', 'Island'],
    ]);
    expect(days.map((day) => day.noteId)).toEqual(['d']);
  });
});

describe('a note of more places than it gives', () => {
  /** `count` pairs of decimal coordinates, one after another, and nothing else. */
  const pairs = (count: number): string =>
    Array.from(
      { length: count },
      (_, at) => `${10 + (at % 60)}.${String(at % 10_000).padStart(4, '0')}, 1.0001`,
    ).join(' ');
  const crowded =
    "09:00 35.6812, 139.7671°12'N 45°30'E https://www.google.com/maps/@35.1234,139.5678,15z " +
    '1.234, 2.345, 3.456, 4.567 http://example.com/12.345,67.891 48°51\'24"N, 2°21\'08"E ';

  it('reads a line of 100,000 pairs only as far as the 200 places a note gives', () => {
    const started = performance.now();
    const places = notePlaces({ type: 'doc', content: [line(pairs(100_000))] });
    expect(performance.now() - started).toBeLessThan(10_000);
    expect(places.map((place) => place.ordinal)).toEqual(
      Array.from({ length: 200 }, (_, at) => at + 1),
    );
    expect(places[199]?.lat).toBeCloseTo(10 + (199 % 60) + 0.0199, 9);
  });

  it('keeps the places the line crossing the cap leaves unread in its label, as the server does', () => {
    const places = notePlaces({
      type: 'doc',
      content: [line(pairs(199)), line('12:30 Lunch 37.5665, 126.9780 then 37.5512, 126.9882')],
    });
    expect(places).toHaveLength(200);
    expect(places[199]).toMatchObject({
      line: 1,
      label: 'Lunch then 37.5512, 126.9882',
      time: '12:30',
    });
  });

  it('gives of a line read up to a share the first of its places read whole', () => {
    const where = ({ lat, lng, source, url }: NotePlace) => ({ lat, lng, source, url });
    const whole = notePlaces({ type: 'doc', content: [line(crowded.repeat(20))] });
    expect(new Set(whole.map((place) => place.source)).size).toBe(3);
    for (const before of [120, 150, 199]) {
      const read = notePlaces({
        type: 'doc',
        content: [line(pairs(before)), line(crowded.repeat(20))],
      });
      expect(read.slice(before).map(where)).toEqual(whole.slice(0, 200 - before).map(where));
    }
  });
});
