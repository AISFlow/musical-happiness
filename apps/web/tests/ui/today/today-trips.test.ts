/**
 * The trips of the hub of today name today's note as the trip's screen does
 * (`tripNoteName`): an untitled day from the trip's first day, else by its place
 * among the trip's days, which the server and the backend in memory give it.
 */
import { cleanup, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';

import TodayTrips from '$lib/features/today/TodayTrips.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { TodayTripItem } from '$lib/state/backend.ts';
import { notesOf } from '$lib/state/memory/trip-notes.ts';
import { createTrip } from '$lib/state/trip.svelte.ts';

import { setup } from '../../state/support.ts';

function trip(id: string, over: Partial<TodayTripItem>): TodayTripItem {
  return {
    workspace: {
      workspaceId: 'w',
      workspaceName: 'Home',
      orgId: 'o',
      orgName: 'Org',
      isPersonal: false,
    },
    containerId: id,
    tripTitle: id,
    tripIcon: '',
    startDate: '',
    endDate: '',
    daysUntilStart: 0,
    tasksDone: 0,
    tasksTotal: 0,
    ...over,
  };
}

const note = (title: string, place: number): TodayTripItem['todayNote'] => ({
  noteId: `${title}-${String(place)}`,
  title,
  place,
  tasksDone: 0,
  tasksTotal: 0,
});

function names(trips: TodayTripItem[]): string[] {
  const { container } = render(TodayTrips, {
    props: { trips, spaceOf: () => 'Home', onOpen: () => undefined },
  });
  return [...container.querySelectorAll('[data-testid="today-trip-note"]')].map((line) =>
    line.textContent.trim(),
  );
}

describe("today's note of a trip", () => {
  afterEach(async () => {
    cleanup();
    await setLocale('en', { reload: false });
  });

  it('is named as the trip names it: from its first day, else by its place among the days', async () => {
    // Today is 2026-07-12.
    const trips = [
      trip('under-way', { startDate: '2026-07-10', daysUntilStart: -2, todayNote: note('', 1) }),
      trip('no-start', { todayNote: note('', 2) }),
      trip('starts-later', { startDate: '2026-07-14', daysUntilStart: 2, todayNote: note('', 1) }),
      trip('titled', { todayNote: note('Hallasan', 4) }),
    ];
    expect(names(trips)).toEqual(['Day 3', 'Day 2', 'Day 1', 'Hallasan']);
    cleanup();
    await setLocale('ko', { reload: false });
    expect(names(trips.slice(0, 2))).toEqual(['3일차', '2일차']);
  });

  it('renders SVG fallback icons instead of emoji pictographs while keeping custom trip icons', () => {
    const { container } = render(TodayTrips, {
      props: {
        trips: [
          trip('default-icon', { tripTitle: 'Busan', tripIcon: '', todayNote: note('Arrival', 1) }),
          trip('custom-icon', { tripTitle: 'Jeju', tripIcon: 'J', todayNote: note('Hike', 2) }),
        ],
        spaceOf: () => 'Home',
        onOpen: () => undefined,
      },
    });
    const cards = [...container.querySelectorAll('[data-testid="today-trip"]')];
    expect(cards).toHaveLength(2);
    expect(cards[0]?.textContent).not.toContain('✈️');
    expect(cards[0]?.textContent).not.toContain('📝');
    expect(cards[0]?.querySelectorAll('svg')).toHaveLength(2);
    expect(cards[1]?.textContent).toContain('J');
    expect(cards[1]?.querySelectorAll('svg')).toHaveLength(1);
  });

  it('is given its place among the trip’s days by the backend in memory', async () => {
    const { backend, world } = setup();
    const { today } = await backend.accountToday();
    const later = (days: number): string =>
      new Date(Date.parse(today) + days * 86_400_000).toISOString().slice(0, 10);
    // A trip that starts in three days, whose second day was moved to today.
    const made = await createTrip(backend, world.workspace.id, {
      title: 'Jeju',
      visibility: 'open',
      startDate: later(3),
      endDate: later(5),
    });
    const second = notesOf(world, made.id).filter((one) => one.sectionKind === 'day')[1];
    const page = world.blocks.get(second?.id ?? '');
    if (!page) throw new Error('the trip has no second day');
    page.fields = { ...page.fields, dayDate: today };
    const found = (await backend.accountToday()).trips.find((one) => one.containerId === made.id);
    expect(found?.todayNote).toMatchObject({ noteId: page.id, title: '', place: 2 });
  });
});
