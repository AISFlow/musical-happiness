<!--
  A trip: its title and sums, and a stage of three panes, the notes (an
  overview, a note a day, the Plan B), the open note, and beside them the map
  of the places the notes name with the money (expenses and settling up). The
  stage is as wide as the screen: three panes on a large monitor, the notes
  over the note beside the map and money on a laptop, and one pane at a time
  on a phone (`tab`). The map and the notes' list follow the open note as it is
  typed: its places and tasks are read from its room's document, the others'
  from the trip as read. The
  same for the reader's trip (`edit`, changes allowed by its role) and one read
  by its link (none).
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import { countTasks } from '$lib/editor/body-text.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { daySummary, notePlaces } from '$lib/logic/trip-places.ts';
  import { browserTimeZone } from '$lib/regional.ts';
  import type { MapBasemapConfig } from '$lib/state/backend.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import type { TripNoteStore } from '$lib/state/trip-note.svelte.ts';
  import type { NotePlace, TripNotePlace } from '$lib/state/trip-types.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';

  import ExpensesTab from './ExpensesTab.svelte';
  import type { TripFiles } from './trip-files.ts';
  import { noteName, placesMap, type TripShown, type TripTabName } from './trip-format.ts';
  import TripHead from './TripHead.svelte';
  import TripNotePane from './TripNotePane.svelte';
  import TripNotesNav from './TripNotesNav.svelte';
  import TripPlaceTools from './TripPlaceTools.svelte';
  import TripRouteCalc, { type RoutePlaceOption } from './TripRouteCalc.svelte';
  import TripRouteMap from './TripRouteMap.svelte';

  interface Props {
    trip: TripShown;
    /** The reader's trip, to change; none for one read by its link. */
    edit?: TripStore | undefined;
    /** The note open in its room, on the reader's trip: what its map reads as it is typed. */
    open?: TripNoteStore | undefined;
    /** The body of the note open in its room, drawn by the page (`TripNoteBody`). */
    noteBody?: Snippet | undefined;
    /** The note shown. */
    noteId: string | undefined;
    /** The reader asked for that note; else the page chose it to have one to show. */
    noteAsked?: boolean | undefined;
    onNote: (noteId: string) => void;
    files: TripFiles;
    locale: string;
    tab: TripTabName;
    onTab: (tab: TripTabName) => void;
    /** The reader's own space, where the trip's places stay unless let out. */
    own?: boolean;
    /** Tools at the end of the bar given by the page: the companions' link. */
    tools?: Snippet | undefined;
    /** A word from the page under the bar: what a workbook gave. */
    notice?: Snippet | undefined;
    /** Writes a workbook over the trip; none where the reader may not. */
    onReplace?: ((file: File) => void) | undefined;
    /** Self-hosted same-origin PMTiles vector basemap config, when configured on the server. */
    basemap?: MapBasemapConfig | undefined;
    /** Inserts a Markdown place link into the open trip note; undefined when read-only. */
    onInsertPlace?: ((markdown: string) => Promise<boolean> | boolean) | undefined;
  }

  let {
    trip,
    edit,
    open,
    noteBody,
    noteId,
    noteAsked = false,
    onNote,
    files,
    locale,
    tab,
    onTab,
    own = false,
    tools: pageTools,
    notice,
    onReplace,
    basemap,
    onInsertPlace,
  }: Props = $props();

  /** The map of the open note alone, or of the whole trip. */
  let wholeTrip = $state(false);

  const note = $derived(trip.notes.find((one) => one.id === noteId));
  /**
   * Today where the device is, which goes along on the trip, not where the account's
   * settings are; the note the page opens a trip at is chosen by the same day.
   */
  const clock = new DeviceToday(browserTimeZone);
  const today = $derived(clock.date);
  /** Wide enough for the note to be beside the money (as the styles below have it). */
  const wide = new MediaQuery('min-width: 1024px');
  /**
   * The day of the note the reader is at, chosen or on the screen, or today's: not of
   * another the page chose behind the money. Today's counts, as a trip whose days are
   * its notes' alone has no dates to say that it is on.
   */
  const activeDayDate = $derived(
    note?.sectionKind === 'day' &&
      (noteAsked || tab === 'notes' || wide.current || note.dayDate === today)
      ? note.dayDate
      : undefined,
  );

  /** Guard against async callbacks firing after unmount. */
  let mounted = true;
  $effect(() => () => {
    mounted = false;
  });

  /**
   * The open note's places and tasks as its room's document has them now: once the
   * server's document has arrived, and while it reads as a body; until then,
   * and after, those of the trip as read.
   */
  let live = $state.raw<
    { noteId: string; places: NotePlace[]; tasks: { total: number; checked: number } } | undefined
  >(undefined);
  $effect(() => {
    const doc = open?.room?.doc;
    const id = open?.noteId;
    live = undefined;
    if (!doc || !id) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const read = (): void => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        void import('$lib/editor/room-body.ts')
          .then(({ bodyOfDoc }) => {
            if (!alive) return;
            const body = bodyOfDoc(doc);
            const tasks = body ? countTasks(body) : { total: 0, checked: 0 };
            live = body === undefined ? undefined : { noteId: id, places: notePlaces(body), tasks };
          })
          .catch(() => {
            if (alive) live = undefined;
          });
      }, 300);
    };
    read();
    doc.on('update', read);
    return () => {
      alive = false;
      clearTimeout(timer);
      doc.off('update', read);
    };
  });

  /** The trip's notes, the open one's tasks counted as it is being written. */
  const notes = $derived.by(() => {
    const written = live;
    if (!written) return trip.notes;
    return trip.notes.map((one) =>
      one.id === written.noteId
        ? { ...one, tasksDone: written.tasks.checked, tasksTotal: written.tasks.total }
        : one,
    );
  });

  /** The trip's places and days, the open note's as it is being written. */
  const places = $derived.by((): { places: TripNotePlace[]; days: TripShown['daySummaries'] } => {
    const written = live && trip.notes.find((one) => one.id === live?.noteId);
    if (!live || !written) return { places: trip.extractedPlaces, days: trip.daySummaries };
    const mine = live.places.map((place) => ({
      ...place,
      noteId: written.id,
      sectionKind: written.sectionKind,
      ...(written.dayDate ? { dayDate: written.dayDate } : {}),
    }));
    const others = trip.extractedPlaces.filter((place) => place.noteId !== written.id);
    const at = trip.notes.findIndex((one) => one.id === written.id);
    const before = new Set(trip.notes.slice(0, at).map((one) => one.id));
    return {
      places: [
        ...others.filter((p) => before.has(p.noteId)),
        ...mine,
        ...others.filter((p) => !before.has(p.noteId)),
      ],
      days: trip.daySummaries.map((day) =>
        day.noteId === written.id ? daySummary(written, live?.places ?? []) : day,
      ),
    };
  });
  const day = $derived(places.days.find((one) => one.noteId === noteId));
  const noteHasPlaces = $derived(places.places.some((place) => place.noteId === noteId));
  const mapped = $derived(
    placesMap(places.places, places.days, wholeTrip || !noteHasPlaces ? undefined : noteId),
  );
  const totalKm = $derived(places.days.reduce((sum, one) => sum + one.distanceKm, 0));
  /** The day the map shows, when it shows one note's: its picture is of that day. */
  const shownDay = $derived(wholeTrip || !noteHasPlaces ? undefined : (note?.dayDate ?? undefined));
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

  const geoToolsAllowed = $derived(Boolean(edit && trip.settings.allowExternalGeo));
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

  function deleteNote(): void {
    if (!edit || !note) return;
    const at = trip.notes.findIndex((one) => one.id === note.id);
    const next = trip.notes[at + 1] ?? trip.notes[at - 1];
    // dropped: the store keeps a refusal in `problem`, which the trip's head shows, and puts the note back
    void edit.removeNote(note.id).catch(() => undefined);
    if (next) onNote(next.id);
  }
</script>

<div class="trip-screen" data-testid="trip-screen" data-pane={tab}>
  <TripHead
    {trip}
    {edit}
    {own}
    {totalKm}
    hasLivePlaces={places.places.length > 0}
    {tab}
    {onTab}
    tools={pageTools}
    {notice}
    {onReplace}
  />
  <div class="trip-stage" data-testid="trip-stage">
    <div class="trip-notes">
      <TripNotesNav
        {notes}
        days={places.days}
        startDate={trip.settings.startDate}
        {today}
        selected={noteId}
        onSelect={onNote}
        onAddDay={edit?.canEdit
          ? (draft: { dayDate?: string; after?: string }) => {
              const store = edit;
              void store.addNote({ ...draft, sectionKind: 'day' }).then(
                (made) => {
                  if (mounted && !store.closed) onNote(made.id);
                },
                () => undefined,
              );
            }
          : undefined}
      />
      {#if note}
        {#key note.id}
          <TripNotePane
            {note}
            name={noteName(note, trip.notes, trip.settings.startDate)}
            {day}
            body={open?.noteId === note.id ? noteBody : undefined}
            {edit}
            onDelete={trip.notes.length > 1 ? deleteNote : undefined}
          />
        {/key}
      {/if}
    </div>
    <aside class="trip-side" aria-label={m.trip_tab_map()}>
      <section class="trip-map" data-testid="trip-map-pane">
        <div class="trip-map-head">
          <span class="trip-map-title">{m.trip_route_map()}</span>
          {#if noteHasPlaces}
            <button
              type="button"
              class="trip-map-scope"
              aria-pressed={wholeTrip}
              data-testid="trip-map-whole"
              onclick={() => (wholeTrip = !wholeTrip)}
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
            selected={undefined}
            onSelect={() => undefined}
            fitKey={wholeTrip || !noteHasPlaces ? 'all' : (noteId ?? 'all')}
            {picture}
            {basemap}
          />
        {:else}
          <p class="trip-map-empty" data-testid="trip-map-empty">{m.trip_map_empty()}</p>
        {/if}
      </section>
      {#if geoToolsAllowed && edit}
        <div class="trip-geo" data-testid="trip-geo-tools">
          {#if routePlaces.length >= 2}
            <TripRouteCalc {edit} places={routePlaces} />
          {/if}
          <TripPlaceTools {edit} geoStatus={trip.geoStatus} {onInsertPlace} />
        </div>
      {/if}
      <section class="trip-money" data-testid="trip-money-pane">
        {#key trip.container.id}
          <ExpensesTab {trip} {edit} {files} {locale} {today} {activeDayDate} />
        {/key}
      </section>
    </aside>
  </div>
</div>

<style>
  /* Roomy as the `roomy:` variant is: the density chosen, or a finger where none is. */
  :global([data-density='comfortable'])
    .trip-screen
    :global(:is(input[data-slot='input'], select, textarea)) {
    min-height: 2.75rem;
  }
  @media (pointer: coarse) {
    :global(html:not([data-density]))
      .trip-screen
      :global(:is(input[data-slot='input'], select, textarea)) {
      min-height: 2.75rem;
    }
  }
  .trip-screen {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  /* A phone: one pane at a time, as the tab says. */
  .trip-stage {
    flex: 1;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  .trip-notes,
  .trip-side {
    min-width: 0;
  }
  [data-pane='notes'] .trip-side,
  [data-pane='map'] .trip-notes,
  [data-pane='map'] .trip-money,
  [data-pane='money'] .trip-notes,
  [data-pane='money'] .trip-map,
  [data-pane='money'] .trip-geo {
    display: none;
  }
  .trip-geo {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
  }
  .trip-side {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    align-content: start;
    padding: 0.75rem;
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
  /* A laptop: the notes over the open note, beside the map over the money. */
  @media (min-width: 1024px) {
    .trip-stage {
      display: grid;
      grid-template-columns: minmax(0, 1fr) minmax(22rem, 28rem);
      overflow: hidden;
    }
    [data-pane] .trip-notes {
      display: block;
      overflow-y: auto;
      overscroll-behavior: contain;
    }
    [data-pane] .trip-side {
      display: grid;
      overflow-y: auto;
      overscroll-behavior: contain;
      border-inline-start: 1px solid var(--border);
    }
    [data-pane] .trip-map,
    [data-pane] .trip-geo {
      display: grid;
    }
    [data-pane] .trip-money {
      display: block;
    }
  }
  /* A wide monitor (90rem / 1440px): notes nav, centered prose note, map & money. */
  @media (min-width: 90rem) {
    .trip-stage {
      grid-template-columns: 16rem minmax(0, 1fr) minmax(24rem, 32rem);
    }
    [data-pane] .trip-notes {
      display: contents;
    }
    .trip-notes > :global(.notes-nav) {
      border-inline-end: 1px solid var(--border);
    }
    .trip-notes > :global(.note-pane) {
      overflow-y: auto;
      width: 100%;
      max-width: 52rem;
      margin-inline: auto;
    }
  }
  @media (min-width: 120rem) {
    .trip-stage {
      grid-template-columns: 18rem minmax(0, 1fr) minmax(28rem, 38rem);
    }
    .trip-map {
      min-height: 28rem;
    }
  }
  @media (min-width: 2200px) {
    .trip-stage {
      grid-template-columns: 20rem minmax(0, 1fr) minmax(32rem, 44rem);
    }
    .trip-map {
      min-height: 32rem;
    }
  }
</style>
