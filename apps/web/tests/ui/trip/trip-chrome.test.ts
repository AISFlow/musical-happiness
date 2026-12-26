import { cleanup, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import TripNotePane from '$lib/features/trip/TripNotePane.svelte';
import TripNotesNav from '$lib/features/trip/TripNotesNav.svelte';
import TripRouteSvg from '$lib/features/trip/TripRouteSvg.svelte';
import { tripVectorPins } from '$lib/features/trip/trip-map-pins.ts';
import type { TripDaySummary, TripNote } from '$lib/state/trip-types.ts';

afterEach(cleanup);

function makeNote(
  id: string,
  sectionKind: TripNote['sectionKind'],
  title: string,
  dayDate: string | null = null,
): TripNote {
  return {
    id,
    tripId: 'trip-1',
    title,
    sectionKind,
    dayDate,
    order: id,
    body: null,
    tasksDone: 0,
    tasksTotal: 0,
    createdBy: 'u1',
    modifiedBy: 'u1',
    createdAt: 1,
    updatedAt: 1,
  };
}

describe('trip UI chrome renders SVG/ASCII marks without supplemental emoji pictographs', () => {
  it('renders TripNotesNav section marks using SVG icons and a geometric B badge', () => {
    const notes = [
      makeNote('n1', 'overview', 'Overview'),
      makeNote('n2', 'day', 'Arrival', '2027-05-01'),
      makeNote('n3', 'plan_b', 'Rainy Day'),
    ];
    const { container } = render(TripNotesNav, {
      props: {
        notes,
        days: [],
        startDate: '2027-05-01',
        today: '2027-04-01',
        selected: 'n2',
        onSelect: vi.fn(),
      },
    });
    const items = [...container.querySelectorAll('[data-testid="trip-note-item"]')];
    expect(items).toHaveLength(3);
    for (const emoji of ['📋', '📅', '🅱️']) {
      expect(container.textContent).not.toContain(emoji);
    }
    expect(items[0]?.querySelector('svg')).not.toBeNull();
    expect(items[1]?.querySelector('svg')).not.toBeNull();
    expect(items[2]?.querySelector('.plan-b-mark')?.textContent).toBe('B');
  });

  it('renders TripNotePane transit legs with Lucide SVG icons', () => {
    const note = makeNote('n2', 'day', 'Day 1', '2027-05-01');
    const day: TripDaySummary = {
      noteId: 'n2',
      dayDate: '2027-05-01',
      placeCount: 6,
      distanceKm: 42.5,
      minutes: 120,
      legs: [
        { fromOrdinal: 1, toOrdinal: 2, distanceKm: 12, minutes: 20, mode: 'drive' },
        { fromOrdinal: 2, toOrdinal: 3, distanceKm: 1.5, minutes: 18, mode: 'walk' },
        { fromOrdinal: 3, toOrdinal: 4, distanceKm: 8, minutes: 22, mode: 'transit' },
        { fromOrdinal: 4, toOrdinal: 5, distanceKm: 15, minutes: 35, mode: 'flight' },
        { fromOrdinal: 5, toOrdinal: 6, distanceKm: 6, minutes: 25, mode: 'ferry' },
      ],
    };
    const { container } = render(TripNotePane, {
      props: { note, name: 'Day 1', day },
    });
    const route = container.querySelector('[data-testid="trip-note-route"]');
    expect(route).not.toBeNull();
    for (const emoji of ['🚗', '🚶', '🚆', '✈️', '⛴️']) {
      expect(route?.textContent).not.toContain(emoji);
    }
    expect(route?.querySelectorAll('svg')).toHaveLength(5);
  });

  it('renders SVG badge H for lodgings in TripRouteSvg and tripVectorPins', () => {
    const lodgings = [{ id: 'l1', lat: 35.68, lng: 139.76, title: 'Station Hotel' }];
    const { container } = render(TripRouteSvg, {
      props: {
        width: 400,
        height: 300,
        view: { center: { x: 0.888, y: 0.393 }, scale: 65536 },
        placed: [],
        numbers: new Map(),
        lodgings,
        planB: [],
        legs: [],
        selected: undefined,
        empty: false,
        onSelect: vi.fn(),
        onpointerdown: vi.fn(),
        onpointermove: vi.fn(),
        onpointerup: vi.fn(),
        onwheel: vi.fn(),
      },
    });
    const mark = container.querySelector('[data-testid="trip-map-lodging"]');
    expect(mark?.tagName.toLowerCase()).toBe('g');
    expect(mark?.querySelector('rect')).not.toBeNull();
    expect(mark?.querySelector('text')?.textContent).toBe('H');
    expect(mark?.querySelector('title')?.textContent).toBe('Station Hotel');
    expect(container.textContent).not.toContain('🏨');

    const pins = tripVectorPins([], new Map(), lodgings, [], undefined);
    expect(pins[0]?.badge).toBe('H');
  });
});
