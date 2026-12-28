/** The map and the timeline of a trip choose the same stop, on either, as its note is written. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import TripMapPane from '$lib/features/trip/TripMapPane.svelte';

import { daySummaryOf, notePlace } from '../../logic/support/trip-fixtures.ts';
import { shownTrip } from './trip-shown.ts';

/** The vector map as it is given its pins: drawing them is its own (`VectorMap`). */
let vector: { pins: unknown; onSelectPin: (id: string) => void } | undefined;
vi.mock(import('$lib/components/vector-map/VectorMap.svelte'), () => ({
  default: ((_anchor: unknown, props: typeof vector) => {
    vector = props;
  }) as never,
}));

const scrolled = vi.fn();

beforeEach(() => {
  Element.prototype.scrollIntoView = scrolled;
  vi.stubGlobal(
    'ResizeObserver',
    class {
      readonly #told: ResizeObserverCallback;
      constructor(told: ResizeObserverCallback) {
        this.#told = told;
      }
      observe(target: Element): void {
        const contentRect = { width: 400, height: 300 };
        this.#told([{ target, contentRect } as ResizeObserverEntry], this);
      }
      unobserve(): void {
        // Nothing is watched.
      }
      disconnect(): void {
        // Nothing is watched.
      }
    },
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  scrolled.mockClear();
});

const PLACES = [
  notePlace('first', 1, { time: '09:00', label: 'Pier', lat: 33.4, lng: 126.9 }),
  notePlace('first', 2, { label: 'Market', url: 'https://maps.example/m', lat: 33.5, lng: 126.5 }),
  notePlace('second', 1, { label: 'Ridge', url: 'javascript:alert(1)', lat: 33.36, lng: 126.53 }),
  notePlace('overview', 1, { label: 'Inn', sectionKind: 'overview', lat: 33.45, lng: 126.6 }),
];
function show(noteId: string, places = PLACES) {
  const daySummaries = [
    daySummaryOf('first', places, '2031-05-01'),
    daySummaryOf('second', places, '2031-05-02'),
  ];
  const trip = shownTrip({ extractedPlaces: places, daySummaries });
  const props = { trip, noteId, onNote: vi.fn() };
  return { ...render(TripMapPane, { props }), props };
}

const names = (id: string, pressed?: boolean): string[] =>
  screen
    .queryAllByTestId(id)
    .filter((one) => pressed === undefined || one.ariaPressed === String(pressed))
    .map((one) => (one.ariaLabel ?? one.querySelector('.name')?.textContent ?? '').trim());
const stop = (name: string): HTMLElement => screen.getByRole('button', { name: RegExp(name) });

it('has the stops of the open day, or of all days, as the map does', async () => {
  const { props } = show('first');
  expect(names('trip-timeline-stop')).toEqual(['Pier', 'Market']);
  expect(screen.getByTestId('trip-timeline-leg')).toHaveTextContent('Walk 1 km · 10 min');
  await fireEvent.click(screen.getByTestId('trip-map-whole'));
  expect(names('trip-timeline-stop')).toEqual(['Pier', 'Market', 'Ridge']);
  expect(names('trip-map-pin')).toEqual(['① Pier', '② Market', '① Ridge']);
  await fireEvent.click(screen.getAllByTestId('trip-timeline-day')[1] ?? expect.fail('no day 2'));
  expect(props.onNote).toHaveBeenCalledWith('second');
});

it('chooses a stop on both, tells where it is, and lets it go when pressed again', async () => {
  show('first');
  await fireEvent.click(stop('Market Coord'));
  expect(names('trip-map-pin', true)).toEqual(['② Market']);
  expect(screen.getByTestId('trip-timeline-where')).toHaveTextContent('33.50000, 126.50000');
  expect(screen.getByRole('link')).toHaveAttribute('href', 'https://maps.example/m');

  scrolled.mockClear();
  await fireEvent.click(screen.getByRole('button', { name: '① Pier' }));
  expect(names('trip-timeline-stop', true)).toEqual(['Pier']);
  expect(scrolled.mock.contexts).toEqual([screen.getByText('Pier').closest('[data-stop]')]);
  // Pressed where it is seen, over any pin at the same spot.
  await fireEvent.click(document.querySelector('.map-pin[aria-hidden]') ?? expect.fail('no pin'));
  expect(names('trip-timeline-stop', true)).toEqual([]);
});

it('keeps the stop chosen as its number moves, and does not scroll back to it as read again', async () => {
  const { rerender, props } = show('first');
  await fireEvent.click(stop('Market Coord'));
  scrolled.mockClear();
  await rerender({ ...props, trip: { ...props.trip } });
  expect(names('trip-map-pin', true)).toEqual(['② Market']);
  expect(scrolled).not.toHaveBeenCalled();
  const moved = [
    notePlace('first', 1, { label: 'Bakery', lat: 33.41, lng: 126.8 }),
    ...PLACES.map((place) =>
      place.noteId === 'first' ? { ...place, ordinal: place.ordinal + 1 } : place,
    ),
  ];
  await rerender({ ...props, trip: { ...props.trip, extractedPlaces: moved } });
  expect(names('trip-map-pin', true)).toEqual(['③ Market']);
  // Another note opened, nothing of it is chosen.
  await rerender({ ...props, noteId: 'second' });
  expect(names('trip-timeline-stop', true)).toEqual([]);
});

it('shows the whole trip for a stop the map of the overview leaves out, and no link of a script', async () => {
  show('overview');
  expect(names('trip-timeline-stop')).toEqual(['Pier', 'Market', 'Ridge']);
  expect(names('trip-map-pin')).toEqual([]);
  await fireEvent.click(stop('Ridge Coord'));
  expect(screen.getByTestId('trip-map-whole')).toHaveAttribute('aria-pressed', 'true');
  expect(names('trip-map-pin', true)).toEqual(['① Ridge']);
  expect(screen.queryByRole('link')).toBeNull();
  // Back to the overview's map, which has no pin for it.
  await fireEvent.click(screen.getByTestId('trip-map-whole'));
  expect(names('trip-timeline-stop', true)).toEqual([]);
});

it('gives the vector map the stop chosen, and no pins anew as the same trip is read again', async () => {
  const { rerender, props } = show('first');
  const basemap = { available: true, basePath: '/map' };
  await rerender({ ...props, basemap });
  await waitFor(() => {
    expect(vector).toBeDefined();
  });
  vector?.onSelectPin('first:2');
  await waitFor(() => {
    expect(vector?.pins).toContainEqual(expect.objectContaining({ id: 'first:2', selected: true }));
  });
  expect(names('trip-timeline-stop', true)).toEqual(['Market']);
  // The map goes back to the stop chosen with each new list: from where the reader moved it.
  const given = vector?.pins;
  await rerender({ ...props, basemap, trip: shownTrip(structuredClone(props.trip)) });
  expect(vector?.pins).toBe(given);
  // A lodging and a place in reserve are no stops.
  vector?.onSelectPin('lodging:lodging:overview:1');
  expect(names('trip-timeline-stop', true)).toEqual(['Market']);
});
