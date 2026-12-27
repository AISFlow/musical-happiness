<!--
  A trip: its title and sums, and a stage of three panes, the notes (an
  overview, a note a day, the Plan B), the open note, and beside them the map
  of the places the notes name with its timeline (`TripMapPane`) and the money
  (expenses and settling up). The stage is as wide as the screen: three panes on a large monitor, the notes
  over the note beside the map and money on a laptop, and one pane at a time
  on a phone (`tab`). The map, the notes' list and what is saved of the trip follow
  the open note as it is typed: it is read from its room's document, the others
  from the trip as read. The same for the reader's trip (`edit`, changes allowed by its role) and one read
  by its link (none).
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import { countTasks } from '$lib/editor/body-text.ts';
  import type { DocNode } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { daySummary, notePlaces } from '$lib/logic/trip-places.ts';
  import { browserTimeZone } from '$lib/regional.ts';
  import type { MapBasemapConfig } from '$lib/state/backend.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import type { TripNoteStore } from '$lib/state/trip-note.svelte.ts';
  import type { TripNote, TripNotePlace } from '$lib/state/trip-types.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';

  import ExpensesTab from './ExpensesTab.svelte';
  import type { TripFiles } from './trip-files.ts';
  import { noteName, type TripShown, type TripTabName } from './trip-format.ts';
  import TripHead from './TripHead.svelte';
  import TripMapPane from './TripMapPane.svelte';
  import TripNotePane from './TripNotePane.svelte';
  import TripNotesNav from './TripNotesNav.svelte';
  import TripPassportButton from './TripPassportButton.svelte';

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
   * The open note as its room's document has it now: once the server's document has
   * arrived, and while it reads as a body; until then, and after, that of the trip as read.
   */
  let live = $state.raw<{ noteId: string; body: DocNode | null } | undefined>(undefined);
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
            live = body === undefined ? undefined : { noteId: id, body };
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

  /** The trip on the screen: its notes, places and days with the open note as it is being written. */
  const shown = $derived.by((): TripShown => {
    const at = live ? trip.notes.findIndex((one) => one.id === live?.noteId) : -1;
    const read = trip.notes[at];
    if (!live || !read) return trip;
    const { body } = live;
    const { total, checked } = body ? countTasks(body) : { total: 0, checked: 0 };
    const written: TripNote = {
      ...read,
      body: body && { ...body },
      tasksDone: checked,
      tasksTotal: total,
    };
    const found = notePlaces(body);
    const mine = found.map((place): TripNotePlace => ({
      ...place,
      noteId: read.id,
      sectionKind: read.sectionKind,
      ...(read.dayDate ? { dayDate: read.dayDate } : {}),
    }));
    const before = new Set(trip.notes.slice(0, at).map((one) => one.id));
    const others = trip.extractedPlaces.filter((place) => place.noteId !== read.id);
    return {
      ...trip,
      notes: trip.notes.with(at, written),
      extractedPlaces: [
        ...others.filter((place) => before.has(place.noteId)),
        ...mine,
        ...others.filter((place) => !before.has(place.noteId)),
      ],
      daySummaries: trip.daySummaries.map((day) =>
        day.noteId === read.id ? daySummary(written, found) : day,
      ),
    };
  });
  const day = $derived(shown.daySummaries.find((one) => one.noteId === noteId));
  const totalKm = $derived(shown.daySummaries.reduce((sum, one) => sum + one.distanceKm, 0));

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
    trip={shown}
    {edit}
    {own}
    {totalKm}
    hasLivePlaces={shown.extractedPlaces.length > 0}
    {tab}
    {onTab}
    {notice}
    {onReplace}
  >
    {#snippet tools()}
      <TripPassportButton trip={shown} shared={edit === undefined} {files} {locale} />
      {@render pageTools?.()}
    {/snippet}
  </TripHead>
  <div class="trip-stage" data-testid="trip-stage">
    <div class="trip-notes">
      <TripNotesNav
        notes={shown.notes}
        days={shown.daySummaries}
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
      <div class="trip-way">
        {#key trip.container.id}
          <TripMapPane trip={shown} {edit} {noteId} {onNote} {basemap} {onInsertPlace} />
        {/key}
      </div>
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
  [data-pane='money'] .trip-way {
    display: none;
  }
  .trip-way,
  .trip-side {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    align-content: start;
  }
  .trip-side {
    padding: 0.75rem;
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
    [data-pane] .trip-way {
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
  }
  @media (min-width: 2200px) {
    .trip-stage {
      grid-template-columns: 20rem minmax(0, 1fr) minmax(32rem, 44rem);
    }
  }
</style>
