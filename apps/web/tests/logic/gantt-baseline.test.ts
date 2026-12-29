/**
 * The baseline of a Gantt chart (lib/logic/gantt-baseline.ts): how far a card has
 * slipped, and what of a stored text is a baseline.
 */
import { describe, expect, it } from 'vitest';

import type { CalendarDate } from '$lib/logic/dates.ts';
import {
  MOST_STORED,
  movedFrom,
  parseBaseline,
  slipsOf,
  slipSummary,
  storedBaseline,
  takeBaseline,
} from '$lib/logic/gantt-baseline.ts';

const day = (text: string): CalendarDate => text as CalendarDate;
const bar = (id: string, first: string, last = first) => ({
  id,
  first: day(first),
  last: day(last),
});
const TAKEN = [
  bar('late', '2026-12-28', '2026-12-31'),
  bar('early', '2026-12-10', '2026-12-20'),
  bar('longer', '2026-12-10', '2026-12-20'),
  bar('same', '2026-12-01'),
  bar('gone', '2026-12-01'),
];
const baseline = takeBaseline(TAKEN, 'due', day('2026-12-14'));

describe('a baseline', () => {
  it('tells how much later or earlier each card ends, over the end of a year too', () => {
    const slips = slipsOf(baseline, [
      bar('late', '2026-12-30', '2027-01-04'),
      bar('early', '2026-12-08', '2026-12-17'),
      bar('longer', '2026-12-05', '2026-12-20'),
      bar('same', '2026-12-01'),
      bar('new', '2026-12-01'),
    ]);
    expect([...slips].map(([id, { days, moved }]) => [id, days, moved])).toEqual([
      ['late', 4, true],
      ['early', -3, true],
      ['longer', 0, true],
      ['same', 0, false],
    ]);
    expect(slipSummary(slips.values())).toEqual({ late: 1, mostLate: 4, early: 1, mostEarly: 3 });
    expect(movedFrom(slips.values()).map(({ first }) => first)).toEqual([
      '2026-12-28',
      '2026-12-10',
      '2026-12-10',
    ]);
  });

  it('comes back from what the device keeps', () => {
    expect(parseBaseline(JSON.parse(JSON.stringify(storedBaseline(baseline))))).toEqual(baseline);
  });

  it('is not for a device to keep once the board is very large', () => {
    const cards = Array.from({ length: MOST_STORED + 1 }, (_, at) => bar(`${at}`, '2026-12-01'));
    const of = (count: number) =>
      storedBaseline(takeBaseline(cards.slice(0, count), 'due', day('2026-12-14')));
    expect([of(MOST_STORED) === undefined, of(MOST_STORED + 1)]).toEqual([false, undefined]);
  });

  const stored = { version: 1, takenOn: '2026-12-14', property: 'due', cards: {} };
  it.each([
    ['nothing', undefined],
    ['null', null],
    ['a list', [stored]],
    ['a text', 'baseline'],
    ['another version', { ...stored, version: 2 }],
    ['no day', { ...stored, takenOn: '2026-02-30' }],
    ['no property', { ...stored, property: 7 }],
    ['cards in a list', { ...stored, cards: [] }],
  ])('is none where the device keeps %s', (_, value) => {
    expect(parseBaseline(value)).toBeUndefined();
  });

  it('leaves out only the cards whose days are none', () => {
    const cards = {
      good: ['2026-12-01', '2026-12-02'],
      backwards: ['2026-12-02', '2026-12-01'],
      short: ['2026-12-01'],
      word: ['soon', '2026-12-02'],
      number: 5,
    };
    expect([...(parseBaseline({ ...stored, cards })?.days.keys() ?? [])]).toEqual(['good']);
  });
});
