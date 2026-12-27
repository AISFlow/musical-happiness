<!--
  The way of a trip: the map of the open day's places, or of all days, and under it the
  same stops as a timeline. A stop chosen on either is chosen on both; it is let go as
  another note is opened. On a phone the map stays in view over the timeline; on a wider
  screen the timeline scrolls in itself. Then the tools of the map service, where the trip
  may use it. The places are given as they are being written.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { placeAgain, placeKey, tripTimeline } from '$lib/logic/trip-timeline.ts';
  import type { MapBasemapConfig } from '$lib/state/backend.ts';
  import type { TripNotePlace } from '$lib/state/trip-types.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';

  import { noteName, placesMap, type TripShown } from './trip-format.ts';
  import TripPlaceTools from './TripPlaceTools.svelte';
  import TripRouteCalc, { type RoutePlaceOption } from './TripRouteCalc.svelte';
  import TripRouteMap from './TripRouteMap.svelte';
  import TripTimeline from './TripTimeline.svelte';

  interface Props {
    /** The trip, its places and days as they are being written. */
    trip: TripShown;
    edit?: TripStore | undefined;
    noteId: string | undefined;
    onNote: (noteId: string) => void;
    basemap?: MapBasemapConfig | undefined;
    onInsertPlace?: ((markdown: string) => Promise<boolean> | boolean) | undefined;
  }

  let { trip, edit, noteId, onNote, basemap, onInsertPlace }: Props = $props();

  /** The map of the open note alone, or of the whole trip. */
  let wholeTrip = $state(false);

  const places = $derived(trip.extractedPlaces);
  const note = $derived(trip.notes.find((one) => one.id === noteId));
  const noteHasPlaces = $derived(places.some((place) => place.noteId === noteId));
  /** The note whose places alone are shown; none while the whole trip's are. */
  const only = $derived(wholeTrip || !noteHasPlaces ? undefined : noteId);
  const mapped = $derived(placesMap(places, trip.daySummaries, only));
  /** That of the same day; of a note that is no day, all days, as it has no stops of its own. */
  const timeline = $derived(
    tripTimeline(places, trip.daySummaries, note?.sectionKind === 'day' ? only : undefined),
  );

  const none = (_note: string | undefined): TripNotePlace | undefined => undefined;
  /** The note open as a value of its own: the same note given again lets nothing go. */
  const openNote = $derived(noteId);
  let picked = $derived(none(openNote));
  const selected = $derived.by(() => {
    const place = picked && placeAgain(places, picked);
    return place && placeKey(place);
  });

  function select(id: string): void {
    const next = id === selected ? undefined : places.find((place) => placeKey(place) === id);
    // A stop of the timeline that the map of the overview or the Plan B leaves out.
    if (next && !mapped.numbers.has(id)) wholeTrip = true;
    picked = next;
  }

  function toggleWhole(): void {
    wholeTrip = !wholeTrip;
    // A stop of another day is not on the open note's map: it would stay chosen without a pin.
    if (selected !== undefined && !mapped.numbers.has(selected)) picked = undefined;
  }

  /** The day the map shows, when it shows one note's: its picture is of that day. */
  const shownDay = $derived(only ? (note?.dayDate ?? undefined) : undefined);
  /** The map service's picture of the days shown, where the trip may use it. */
  const picture = $derived(
    edit && trip.geoStatus?.externalGeoAllowed
      ? async (width: number, height: number, signal: AbortSignal) => {
          const store = edit;
          const api = await store.api();
          return api.staticMap(
            store.workspaceId,
            store.tripId,
            { day: shownDay, width, height },
            signal,
          );
        }
      : undefined,
  );

  const routePlaces = $derived<RoutePlaceOption[]>(
    [...mapped.stops, ...mapped.lodgings, ...mapped.planB]
      .filter((place) => Number.isFinite(place.lat) && Number.isFinite(place.lng))
      .map((place) => ({
        id: place.id,
        label: place.title || `${place.lat.toFixed(4)}, ${place.lng.toFixed(4)}`,
        lat: place.lat,
        lng: place.lng,
      })),
  );

  function nameOf(id: string): string {
    const day = trip.notes.find((one) => one.id === id);
    return day ? noteName(day, trip.notes, trip.settings.startDate) : '';
  }
</script>

<div class="way">
  <section class="trip-map" data-testid="trip-map-pane">
    <div class="trip-map-head">
      <span class="trip-map-title">{m.trip_route_map()}</span>
      {#if noteHasPlaces}
        <button
          type="button"
          class="trip-map-scope"
          aria-pressed={wholeTrip}
          data-testid="trip-map-whole"
          onclick={toggleWhole}
        >
          {m.trip_all_days()}
        </button>
      {/if}
    </div>
    {#if mapped.stops.length + mapped.lodgings.length + mapped.planB.length > 0}
      <TripRouteMap
        stops={mapped.stops}
        numbers={mapped.numbers}
        lodgings={mapped.lodgings}
        planB={mapped.planB}
        {selected}
        onSelect={select}
        fitKey={only ?? 'all'}
        {picture}
        {basemap}
      />
    {:else}
      <p class="trip-map-empty" data-testid="trip-map-empty">{m.trip_map_empty()}</p>
    {/if}
  </section>
  {#if timeline.some((day) => day.stops.length > 0)}
    <div class="timeline-scroll">
      <TripTimeline days={timeline} {nameOf} {noteId} {onNote} {selected} onSelect={select} />
    </div>
  {/if}
</div>
{#if edit && trip.settings.allowExternalGeo}
  <div class="trip-geo" data-testid="trip-geo-tools">
    {#if routePlaces.length >= 2}
      <TripRouteCalc {edit} places={routePlaces} />
    {/if}
    <TripPlaceTools {edit} geoStatus={trip.geoStatus} {onInsertPlace} />
  </div>
{/if}

<style>
  .way {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }
  .trip-geo {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
  }
  .trip-map {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: auto minmax(18rem, 1fr);
    gap: 0.5rem;
    min-height: 22rem;
  }
  .trip-map-head {
    display: flex;
    gap: 0.5rem;
    align-items: center;
  }
  .trip-map-title {
    font-size: var(--text-sm);
    font-weight: 500;
  }
  .trip-map-scope {
    min-height: 2.75rem;
    margin-inline-start: auto;
    padding: 0 0.75rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    font-size: var(--text-sm);
  }
  .trip-map-scope:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  .trip-map-scope[aria-pressed='true'] {
    background: var(--accent);
  }
  .trip-map-empty {
    padding: 1rem;
    color: var(--muted-foreground);
    font-size: var(--text-sm);
  }
  /*
    A phone held upright: the map stays over the timeline, which moves it as a stop is pressed.
    It gives way to the timeline where a browser's bars leave less height (Safari's on an iPhone).
  */
  @media (max-width: 1023.98px) and (min-height: 36rem) {
    .way {
      --trip-map-height: clamp(11rem, 100dvh - 30rem, 18rem);
      --trip-map-min: 0;
      --trip-map-cover: calc(var(--trip-map-height) + 3.75rem);
    }
    .trip-map {
      position: sticky;
      top: 0;
      z-index: 1;
      grid-template-rows: auto var(--trip-map-height);
      min-height: 0;
      padding-bottom: 0.5rem;
      background: var(--background);
    }
  }
  @media (min-width: 1024px) {
    .timeline-scroll {
      max-height: 24rem;
      overflow-y: auto;
      overscroll-behavior: contain;
    }
  }
  @media (min-width: 120rem) {
    .trip-map {
      min-height: 28rem;
    }
  }
  @media (min-width: 2200px) {
    .trip-map {
      min-height: 32rem;
    }
  }
</style>
