/**
 * The day a new expense starts on where the page opens a trip at its money on a
 * phone: the note asked for in the address is the reader's choice, the one the
 * page falls back to behind the money is not. Every name is made up.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Router } from '../../../src/app/router.svelte.ts';
import TripPage from '../../../src/app/TripPage.svelte';
import { createTrip } from '$lib/state/trip.svelte.ts';

import { setup } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

/**
 * The money of a trip on its third day, opened on a phone: with that day's note deleted, or
 * (`dates: false`) there, in a trip whose settings have no dates, as New trip makes one.
 */
async function expenseDayAt(
  asked: 'first' | undefined,
  { dates = true }: { dates?: boolean } = {},
): Promise<string> {
  // Noon of the third day where the device is, whatever its time zone.
  vi.useFakeTimers({ toFake: ['Date'], now: new Date(2031, 4, 3, 12) });
  const { world, backend, workspace } = setup();
  await workspace.load();
  const workspaceId = world.workspace.id;
  const { id: tripId } = await createTrip(backend, workspaceId, {
    title: 'Coast Trip',
    visibility: 'open',
    startDate: '2031-05-01',
    endDate: '2031-05-04',
  });
  const trips = await backend.trips();
  const { notes } = await trips.snapshot(workspaceId, tripId);
  const noteOf = (day: string): string =>
    notes.find((note) => note.dayDate === day)?.id ?? expect.fail(`no note of ${day}`);
  if (dates) await trips.removeNote(workspaceId, tripId, noteOf('2031-05-03'));
  else await trips.putSettings(workspaceId, tripId, { startDate: '', endDate: '' });
  const { settings } = await trips.snapshot(workspaceId, tripId);
  expect(Boolean(settings.startDate)).toBe(dates);
  const router = {
    route: {
      kind: 'trip',
      workspaceId,
      tripId,
      tripTab: 'money',
      tripNote: asked && noteOf('2031-05-01'),
    },
    go: vi.fn(),
    href: () => '',
  } as unknown as Router;
  render(TripPage, { workspace, router });
  await fireEvent.click(await screen.findByTestId('trip-add-expense'));
  return (await screen.findByTestId<HTMLInputElement>('trip-expense-day')).value;
}

describe('a new expense at the money of a trip on a phone', () => {
  it('is of today where the address asks for no note', async () => {
    expect(await expenseDayAt(undefined)).toBe('2031-05-03');
  });

  it('is of today on a trip without dates of its own, whose note of today is open', async () => {
    expect(await expenseDayAt(undefined, { dates: false })).toBe('2031-05-03');
  });

  it('is of the day whose note the address asks for', async () => {
    expect(await expenseDayAt('first')).toBe('2031-05-01');
  });
});
