import { afterEach, describe, expect, it } from 'vitest';

import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { TripNote } from '$lib/state/trip-types.ts';

import { noteName } from '../../src/lib/features/trip/trip-format.ts';

function note(id: string, fields: Partial<TripNote> = {}): TripNote {
  return {
    id,
    tripId: 'trip-1',
    title: '',
    sectionKind: 'day',
    order: id,
    body: null,
    tasksTotal: 0,
    tasksDone: 0,
    createdBy: 'u1',
    modifiedBy: 'u1',
    createdAt: 0,
    updatedAt: 0,
    ...fields,
  };
}

describe('the name of a trip note', () => {
  afterEach(async () => {
    await setLocale('en', { reload: false });
  });

  const overview = note('a', { sectionKind: 'overview', title: 'Bookings' });
  const first = note('b', { dayDate: '2026-07-01' });
  const third = note('c', { dayDate: '2026-07-03' });
  const undated = note('d');
  const notes = [overview, first, third, undated];

  it('is its title where it has one', () => {
    expect(noteName(overview, notes, '2026-07-01')).toBe('Bookings');
    expect(noteName({ ...third, title: 'Rest day' }, notes, '2026-07-01')).toBe('Rest day');
  });

  it('names an untitled day as the day of the trip it is, in the reader’s language', async () => {
    expect(noteName(first, notes, '2026-07-01')).toBe('Day 1');
    expect(noteName(third, notes, '2026-07-01')).toBe('Day 3');
    await setLocale('ko', { reload: false });
    expect(noteName(first, notes, '2026-07-01')).toBe('1일차');
    expect(noteName(third, notes, '2026-07-01')).toBe('3일차');
  });

  it('counts a day without a date, or a trip without a start, by its place among the days', () => {
    expect(noteName(undated, notes, '2026-07-01')).toBe('Day 3');
    expect(noteName(third, notes, undefined)).toBe('Day 2');
    expect(noteName(first, notes, '2026-07-02')).toBe('Day 1');
  });

  it('leaves another untitled note untitled', () => {
    expect(noteName(note('e', { sectionKind: 'plan_b' }), notes, '2026-07-01')).toBe(
      '(Untitled note)',
    );
  });
});
