/**
 * Component tests for trip geo tools (`searchTripPlaces`, `parseTripLocation`,
 * `computeTripRoute`) inside `TripScreen`:
 * - nothing offered and nothing sent when `settings.allowExternalGeo` is false
 * - when `allowExternalGeo` is true, searches places, parses map links, and
 *   computes routes between stops, showing refusals beside controls while
 *   preserving typed inputs
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import TripScreen from '$lib/features/trip/TripScreen.svelte';
import { placeMarkdown, tripGeoProblem } from '$lib/features/trip/trip-geo-words.ts';
import type { TripFiles } from '$lib/features/trip/trip-files.ts';
import type { TripShown } from '$lib/features/trip/trip-format.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { TripStore } from '$lib/state/trip.svelte.ts';
import type { Trips } from '$lib/state/trip-types.ts';

const savedResizeObserver = globalThis.ResizeObserver;

beforeEach(() => {
  globalThis.ResizeObserver = class {
    observe(): void {
      /* jsdom stub */
    }
    unobserve(): void {
      /* jsdom stub */
    }
    disconnect(): void {
      /* jsdom stub */
    }
  };
});

afterEach(() => {
  cleanup();
  globalThis.ResizeObserver = savedResizeObserver;
  vi.restoreAllMocks();
});

function makeTrip(options: { allowExternalGeo: boolean; externalGeoAllowed?: boolean }): TripShown {
  const geoAllowed = options.externalGeoAllowed ?? options.allowExternalGeo;
  return {
    container: {
      id: 'trip-1',
      workspaceId: 'ws-1',
      kind: 'trip',
      title: 'Tokyo',
      icon: '✈️',
      description: '',
      isTemplate: false,
      visibility: 'private',
      minimumRole: 'viewer',
      createdBy: 'u1',
      modifiedBy: 'u1',
      showDescription: false,
      templateVersion: 0,
      createdAt: 1,
      updatedAt: 1,
      cardProperties: [],
      properties: {},
    },
    notes: [
      {
        id: 'note-1',
        tripId: 'trip-1',
        title: 'Day 1',
        sectionKind: 'day',
        dayDate: '2027-05-01',
        order: 'a0',
        body: null,
        tasksDone: 0,
        tasksTotal: 0,
        createdBy: 'u1',
        modifiedBy: 'u1',
        createdAt: 1,
        updatedAt: 1,
      },
    ],
    extractedPlaces: [
      {
        noteId: 'note-1',
        sectionKind: 'day',
        dayDate: '2027-05-01',
        ordinal: 1,
        line: 1,
        label: 'Shibuya Station',
        lat: 35.658,
        lng: 139.7016,
        source: 'google_maps_url',
      },
      {
        noteId: 'note-1',
        sectionKind: 'day',
        dayDate: '2027-05-01',
        ordinal: 2,
        line: 2,
        label: 'Tokyo Tower',
        lat: 35.6586,
        lng: 139.7454,
        source: 'google_maps_url',
      },
    ],
    daySummaries: [
      {
        noteId: 'note-1',
        dayDate: '2027-05-01',
        placeCount: 2,
        distanceKm: 4.1,
        minutes: 20,
        legs: [],
      },
    ],
    travelers: [],
    expenses: [],
    settings: {
      containerId: 'trip-1',
      allowExternalGeo: options.allowExternalGeo,
      homeCurrency: 'KRW',
      defaultTripCurrency: 'JPY',
      exchangeRates: {},
      shareHideExpenses: false,
      shareHideSensitiveNotes: false,
      startDate: '2027-05-01',
      endDate: '2027-05-03',
      updatedAt: 1,
    },
    geoStatus: {
      effectiveSource: geoAllowed ? 'org' : 'none',
      externalGeoAllowed: geoAllowed,
      operatorKeyAvailable: false,
    },
    settlement: {
      homeCurrency: 'KRW',
      totalHomeMinor: 0,
      totalsByCategory: [],
      totalsByCurrency: [],
      totalsByDay: [],
      transfers: [],
      travelerBalances: [],
      unassignedExpenseIds: [],
      unassignedHomeMinor: 0,
      unmappedCurrencies: [],
    },
  };
}

function makeEditStore(api: Partial<Trips>): TripStore {
  return {
    workspaceId: 'ws-1',
    tripId: 'trip-1',
    canEdit: true,
    canShare: true,
    canDelete: true,
    problem: undefined,
    closed: false,
    api: () => Promise.resolve(api as unknown as Trips),
  } as unknown as TripStore;
}

const FILES: TripFiles = {
  details: vi.fn(),
  open: vi.fn(),
};

describe('trip geo tools in TripScreen', () => {
  it('offers nothing and sends nothing when allow_external_geo is off', async () => {
    const searchPlaces = vi.fn();
    const parseLocation = vi.fn();
    const computeRoute = vi.fn();

    render(TripScreen, {
      props: {
        trip: makeTrip({ allowExternalGeo: false }),
        edit: makeEditStore({ searchPlaces, parseLocation, computeRoute }),
        noteId: 'note-1',
        onNote: vi.fn(),
        files: FILES,
        locale: 'en',
        tab: 'map',
        onTab: vi.fn(),
        own: true,
      },
    });

    await Promise.resolve();
    expect(screen.queryByTestId('trip-geo-places')).toBeNull();
    expect(screen.queryByTestId('trip-geo-route')).toBeNull();
    expect(searchPlaces).not.toHaveBeenCalled();
    expect(parseLocation).not.toHaveBeenCalled();
    expect(computeRoute).not.toHaveBeenCalled();
  });

  it('wires searchTripPlaces, parseTripLocation, and computeTripRoute when allow_external_geo is on', async () => {
    const searchPlaces = vi
      .fn()
      .mockResolvedValueOnce([
        {
          googlePlaceId: 'place-1',
          title: 'Senso-ji',
          formattedAddress: '2-3-1 Asakusa, Taito',
          lat: 35.7148,
          lng: 139.7967,
        },
      ])
      .mockRejectedValueOnce(
        new BackendError(429, { detail: 'rate limited', reason: 'geo_rate_limited' }),
      );
    const parseLocation = vi
      .fn()
      .mockResolvedValueOnce({
        lat: 35.6762,
        lng: 139.6503,
        label: 'Meiji Shrine',
        source: 'google_maps_url',
      })
      .mockRejectedValueOnce(new BackendError(400, { detail: 'invalid location' }));
    const computeRoute = vi
      .fn()
      .mockResolvedValueOnce({
        distanceKm: 5.2,
        transitMinutes: 18,
        source: 'google_routes',
        routePolyline: null,
      })
      .mockRejectedValueOnce(
        new BackendError(503, { detail: 'unavailable', reason: 'geo_unavailable' }),
      );
    const onInsertPlace = vi.fn().mockResolvedValue(true);

    render(TripScreen, {
      props: {
        trip: makeTrip({ allowExternalGeo: true, externalGeoAllowed: true }),
        edit: makeEditStore({ searchPlaces, parseLocation, computeRoute }),
        noteId: 'note-1',
        onNote: vi.fn(),
        files: FILES,
        locale: 'en',
        tab: 'map',
        onTab: vi.fn(),
        own: true,
        onInsertPlace,
      },
    });

    // 1. Place search: succeeds, inserts Markdown link, then shows rate-limit refusal keeping input.
    const searchInput = screen.getByTestId<HTMLInputElement>('trip-geo-search-input');
    await fireEvent.input(searchInput, { target: { value: 'Senso-ji' } });
    await fireEvent.click(screen.getByTestId('trip-geo-search-submit'));

    await screen.findByText('Senso-ji');
    expect(searchPlaces).toHaveBeenCalledWith(
      'ws-1',
      'trip-1',
      'Senso-ji',
      expect.any(AbortSignal),
    );
    await fireEvent.click(screen.getByTestId('trip-geo-search-insert'));
    await waitFor(() => {
      expect(onInsertPlace).toHaveBeenCalledWith(
        '[Senso-ji](https://www.google.com/maps/search/?api=1&query=35.7148,139.7967)',
      );
    });

    await fireEvent.input(searchInput, { target: { value: 'Shinjuku' } });
    await fireEvent.click(screen.getByTestId('trip-geo-search-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('trip-geo-search-error')).toHaveTextContent(
        'Too many map lookups recently',
      );
    });
    expect(searchInput.value).toBe('Shinjuku');

    // 2. Parse map link: succeeds, inserts link, then shows 400 refusal keeping input.
    const parseInput = screen.getByTestId<HTMLInputElement>('trip-geo-parse-input');
    await fireEvent.input(parseInput, {
      target: { value: 'https://maps.google.com/?q=35.6762,139.6503' },
    });
    await fireEvent.click(screen.getByTestId('trip-geo-parse-submit'));

    await waitFor(() => {
      expect(screen.getByTestId('trip-geo-parse-result')).toHaveTextContent(
        '35.6762, 139.6503 · Meiji Shrine',
      );
    });
    await fireEvent.click(screen.getByTestId('trip-geo-parse-insert'));
    await waitFor(() => {
      expect(onInsertPlace).toHaveBeenCalledWith(
        '[Meiji Shrine](https://www.google.com/maps/search/?api=1&query=35.6762,139.6503)',
      );
    });

    await fireEvent.input(parseInput, { target: { value: 'not-a-place' } });
    await fireEvent.click(screen.getByTestId('trip-geo-parse-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('trip-geo-parse-error')).toBeTruthy();
    });
    expect(parseInput.value).toBe('not-a-place');

    // 3. Compute route between stops: succeeds, then shows 503 refusal.
    await fireEvent.change(screen.getByTestId('trip-geo-route-mode'), {
      target: { value: 'walk' },
    });
    await fireEvent.click(screen.getByTestId('trip-geo-route-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('trip-geo-route-result')).toHaveTextContent(
        '5.2 km · 18 min · Map directions',
      );
    });
    expect(computeRoute).toHaveBeenCalledWith(
      'ws-1',
      'trip-1',
      { lat: 35.658, lng: 139.7016 },
      { lat: 35.6586, lng: 139.7454 },
      'walk',
    );

    await fireEvent.click(screen.getByTestId('trip-geo-route-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('trip-geo-route-error')).toHaveTextContent(
        'The map service did not answer right now',
      );
    });
  });

  it('disables place search when allow_external_geo is on but no org map key is configured', () => {
    render(TripScreen, {
      props: {
        trip: makeTrip({ allowExternalGeo: true, externalGeoAllowed: false }),
        edit: makeEditStore({}),
        noteId: 'note-1',
        onNote: vi.fn(),
        files: FILES,
        locale: 'en',
        tab: 'map',
        onTab: vi.fn(),
      },
    });

    expect(screen.getByTestId('trip-geo-search-input')).toBeDisabled();
    expect(screen.getByTestId('trip-geo-search-submit')).toBeDisabled();
    expect(screen.getByTestId('trip-geo-search-unset')).toBeTruthy();
  });

  it('invalidates pending and displayed route results when destination or mode changes', async () => {
    const trip = makeTrip({ allowExternalGeo: true });
    trip.extractedPlaces.push({
      noteId: 'note-1',
      sectionKind: 'day',
      dayDate: '2027-05-01',
      ordinal: 3,
      line: 3,
      label: 'Ueno Park',
      lat: 35.7148,
      lng: 139.7731,
      source: 'google_maps_url',
    });

    let finishFirst!: (value: {
      distanceKm: number;
      transitMinutes: number;
      source: 'google_routes';
    }) => void;
    const computeRoute = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finishFirst = resolve;
          }),
      )
      .mockResolvedValueOnce({
        distanceKm: 11.4,
        transitMinutes: 32,
        source: 'google_routes' as const,
      });

    render(TripScreen, {
      props: {
        trip,
        edit: makeEditStore({ computeRoute }),
        noteId: 'note-1',
        onNote: vi.fn(),
        files: FILES,
        locale: 'en',
        tab: 'map',
        onTab: vi.fn(),
      },
    });

    const destSelect = screen.getByTestId<HTMLSelectElement>('trip-geo-route-to');
    const modeSelect = screen.getByTestId<HTMLSelectElement>('trip-geo-route-mode');
    const submitBtn = screen.getByTestId<HTMLButtonElement>('trip-geo-route-submit');

    // Start computing route 1 (Shibuya -> Tokyo Tower), then switch destination while pending.
    await fireEvent.click(submitBtn);
    expect(computeRoute).toHaveBeenCalledTimes(1);

    const thirdOption = destSelect.options[2]?.value ?? '';
    await fireEvent.change(destSelect, { target: { value: thirdOption } });
    // Late response for the old destination must be discarded and submit is immediately usable.
    finishFirst({ distanceKm: 5.2, transitMinutes: 18, source: 'google_routes' });
    await Promise.resolve();
    expect(screen.queryByTestId('trip-geo-route-result')).toBeNull();
    expect(submitBtn.disabled).toBe(false);

    // Compute route 2 for the new destination, then switch travel mode -> result clears.
    await fireEvent.click(submitBtn);
    await waitFor(() => {
      expect(screen.getByTestId('trip-geo-route-result')).toHaveTextContent(
        '11 km · 32 min · Map directions',
      );
    });
    await fireEvent.change(modeSelect, { target: { value: 'drive' } });
    expect(screen.queryByTestId('trip-geo-route-result')).toBeNull();
  });

  it('clears stale place search and parsed results when input changes or a newer search fails', async () => {
    const searchPlaces = vi
      .fn()
      .mockResolvedValueOnce([
        {
          googlePlaceId: 'gp-1',
          title: 'Senso-ji',
          formattedAddress: 'Asakusa',
          lat: 35.7148,
          lng: 139.7967,
        },
      ])
      .mockRejectedValueOnce(new BackendError(503, { detail: 'upstream down' }));
    const parseLocation = vi.fn().mockResolvedValueOnce({
      lat: 35.6762,
      lng: 139.6503,
      label: 'Meiji Shrine',
      source: 'coordinates',
    });

    render(TripScreen, {
      props: {
        trip: makeTrip({ allowExternalGeo: true }),
        edit: makeEditStore({ searchPlaces, parseLocation }),
        noteId: 'note-1',
        onNote: vi.fn(),
        onInsertPlace: vi.fn().mockResolvedValue(true),
        files: FILES,
        locale: 'en',
        tab: 'map',
        onTab: vi.fn(),
      },
    });

    const searchInput = screen.getByTestId<HTMLInputElement>('trip-geo-search-input');
    await fireEvent.input(searchInput, { target: { value: 'Senso-ji' } });
    await fireEvent.click(screen.getByTestId('trip-geo-search-submit'));
    await screen.findByText('Senso-ji');

    // Editing search input clears stale actionable results immediately.
    await fireEvent.input(searchInput, { target: { value: 'Kyoto' } });
    expect(screen.queryByTestId('trip-geo-search-results')).toBeNull();

    // Failing search keeps stale results cleared and shows error.
    await fireEvent.click(screen.getByTestId('trip-geo-search-submit'));
    await screen.findByTestId('trip-geo-search-error');
    expect(screen.queryByTestId('trip-geo-search-results')).toBeNull();

    // Editing parse input clears stale parsed result immediately.
    const parseInput = screen.getByTestId<HTMLInputElement>('trip-geo-parse-input');
    await fireEvent.input(parseInput, { target: { value: '35.6762, 139.6503' } });
    await fireEvent.click(screen.getByTestId('trip-geo-parse-submit'));
    await screen.findByTestId('trip-geo-parse-result');

    await fireEvent.input(parseInput, { target: { value: '35.0, 139.0' } });
    expect(screen.queryByTestId('trip-geo-parse-result')).toBeNull();
  });

  it('escapes backslashes and newlines in placeMarkdown and omits internal wording in not-configured copy', () => {
    expect(placeMarkdown('Cafe [Main]\nWing\\', 35.6586, 139.7454)).toBe(
      '[Cafe Main Wing](https://www.google.com/maps/search/?api=1&query=35.6586,139.7454)',
    );
    expect(placeMarkdown('  [\\]\n ', 35.6586, 139.7454)).toBe(
      '[35.6586, 139.7454](https://www.google.com/maps/search/?api=1&query=35.6586,139.7454)',
    );
    const notConfigured = tripGeoProblem(
      new BackendError(503, { detail: 'missing', reason: 'geo_not_configured' }),
      () => 'fallback',
    );
    expect(notConfigured).toBe("Map search isn't set up for this organization yet.");
    expect(notConfigured.toLowerCase()).not.toContain('key');
  });

  it('handles duplicate googlePlaceId, enforces maxlength, and shows feedback when onInsertPlace fails or throws', async () => {
    const searchPlaces = vi.fn().mockResolvedValueOnce([
      {
        googlePlaceId: 'dup-id',
        title: 'Shinjuku South',
        formattedAddress: 'Shinjuku',
        lat: 35.6896,
        lng: 139.7006,
      },
      {
        googlePlaceId: 'dup-id',
        title: 'Shinjuku West',
        formattedAddress: 'Shinjuku',
        lat: 35.6909,
        lng: 139.6989,
      },
    ]);
    const onInsertPlace = vi
      .fn()
      .mockResolvedValueOnce(false)
      .mockRejectedValueOnce(new Error('editor unavailable'));

    render(TripScreen, {
      props: {
        trip: makeTrip({ allowExternalGeo: true }),
        edit: makeEditStore({ searchPlaces }),
        noteId: 'note-1',
        onNote: vi.fn(),
        onInsertPlace,
        files: FILES,
        locale: 'en',
        tab: 'map',
        onTab: vi.fn(),
      },
    });

    const searchInput = screen.getByTestId<HTMLInputElement>('trip-geo-search-input');
    const parseInput = screen.getByTestId<HTMLInputElement>('trip-geo-parse-input');
    expect(searchInput.maxLength).toBe(500);
    expect(parseInput.maxLength).toBe(500);

    await fireEvent.input(searchInput, { target: { value: 'Shinjuku' } });
    await fireEvent.click(screen.getByTestId('trip-geo-search-submit'));

    await screen.findByText('Shinjuku South');
    expect(screen.getByText('Shinjuku West')).toBeTruthy();

    const [firstInsert, secondInsert] = screen.getAllByTestId('trip-geo-search-insert');
    if (!firstInsert || !secondInsert) throw new Error('expected two insert buttons');

    // Returning false shows an alert instead of failing silently.
    await fireEvent.click(firstInsert);
    expect(await screen.findByTestId('trip-geo-insert-error')).toBeTruthy();
    expect(screen.queryByTestId('trip-geo-inserted')).toBeNull();

    // Throwing/rejecting also shows the alert without unhandled rejection.
    await fireEvent.click(secondInsert);
    expect(await screen.findByTestId('trip-geo-insert-error')).toBeTruthy();
  });

  it('handles switching to an added untitled day with no coordinates and deleting it cleanly', async () => {
    const trip = makeTrip({ allowExternalGeo: true });
    trip.notes.push({
      id: 'note-day-2',
      tripId: 'trip-1',
      title: '',
      sectionKind: 'day',
      dayDate: '2027-05-02',
      order: 'a1',
      body: null,
      tasksDone: 0,
      tasksTotal: 0,
      createdBy: 'u1',
      modifiedBy: 'u1',
      createdAt: 1,
      updatedAt: 1,
    });
    render(TripScreen, {
      props: {
        trip,
        edit: makeEditStore({}),
        noteId: 'note-day-2',
        onNote: vi.fn(),
        files: FILES,
        locale: 'en',
        tab: 'notes',
        onTab: vi.fn(),
      },
    });

    await fireEvent.click(screen.getByTestId('trip-note-delete'));
    const confirm = await screen.findByRole('alertdialog');
    expect(confirm).toHaveTextContent('Day 2');
  });
});
