<!--
  The days of a trip as a timeline beside its map: each stop with its time, the number
  its pin has, its name and how it was named, and the way from one to the next. A stop
  pressed is chosen on the map too, and says where it is; pressed again, it is let go. One
  chosen on the map is scrolled to here. A day's head opens the note of that day.
-->
<script lang="ts">
  import { prefersReducedMotion } from 'svelte/motion';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { icsUrl } from '$lib/logic/ics.ts';
  import { coordinatesOf, placeName, type TimelineDay } from '$lib/logic/trip-timeline.ts';

  import { duration, km, modeName, shortDate, sourceName } from './trip-format.ts';
  import TripModeIcon from './TripModeIcon.svelte';

  interface Props {
    days: readonly TimelineDay[];
    /** What a day is called, by its note. */
    nameOf: (noteId: string) => string;
    /** The note open beside the timeline. */
    noteId: string | undefined;
    onNote: (noteId: string) => void;
    /** The stop chosen here or on the map. */
    selected: string | undefined;
    onSelect: (stopId: string) => void;
  }

  let { days, nameOf, noteId, onNote, selected, onSelect }: Props = $props();

  let list = $state<HTMLElement | null>(null);

  // Only as another stop is chosen: read again, the same trip does not scroll back to it.
  $effect(() => {
    if (selected === undefined) return;
    list?.querySelector(`[data-stop="${CSS.escape(selected)}"]`)?.scrollIntoView({
      block: 'nearest',
      behavior: prefersReducedMotion.current ? 'auto' : 'smooth',
    });
  });

  const sums = (day: TimelineDay): string =>
    [
      day.dayDate ? shortDate(day.dayDate) : '',
      day.stops.length > 0
        ? m.trip_note_places({ count: day.stops.length })
        : m.trip_timeline_none(),
      day.distanceKm > 0 ? `${km(day.distanceKm)} · ${duration(day.minutes)}` : '',
    ]
      .filter(Boolean)
      .join(' · ');
</script>

<section
  bind:this={list}
  class="timeline"
  aria-label={m.trip_timeline()}
  data-testid="trip-timeline"
>
  {#each days as day (day.noteId)}
    <button
      type="button"
      class="day"
      aria-current={day.noteId === noteId ? 'page' : undefined}
      data-testid="trip-timeline-day"
      onclick={() => {
        onNote(day.noteId);
      }}
    >
      <span class="day-name">{nameOf(day.noteId)}</span>
      <span class="muted">{sums(day)}</span>
    </button>
    <ol class="stops">
      {#each day.stops as { id, place, leg } (id)}
        {@const chosen = id === selected}
        {@const url = icsUrl(place.url ?? undefined)}
        {#if leg}
          <li class="leg" data-testid="trip-timeline-leg">
            <TripModeIcon mode={leg.mode} />
            <span class="sr-only">{modeName(leg.mode)}</span>
            {km(leg.distanceKm)} · {duration(leg.minutes)}
          </li>
        {/if}
        <li class="stop" data-stop={id} data-chosen={chosen ? '' : undefined}>
          <button
            type="button"
            class="stop-main"
            aria-pressed={chosen}
            data-testid="trip-timeline-stop"
            onclick={() => {
              onSelect(id);
            }}
          >
            <span class="number">{place.ordinal}</span>
            <span class="time">{place.time ?? ''}</span>
            <span class="words">
              <span class="name">{placeName(place)}</span>
              <span class="muted">{sourceName(place.source)}</span>
            </span>
          </button>
          {#if chosen}
            <p class="where" data-testid="trip-timeline-where">
              <span>{coordinatesOf(place)}</span>
              {#if url}
                <a href={url} target="_blank" rel="noopener noreferrer">{m.trip_place_open()}</a>
              {/if}
            </p>
          {/if}
        </li>
      {/each}
    </ol>
  {/each}
</section>

<style>
  .timeline {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-content: start;
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }
  .day,
  .stop-main {
    display: flex;
    gap: 0.5rem;
    align-items: center;
    width: 100%;
    min-width: 0;
    min-height: 2.75rem;
    padding: 0.25rem 0.5rem;
    border-radius: var(--radius-md);
    text-align: start;
  }
  .day {
    justify-content: space-between;
  }
  .day-name {
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .day[aria-current] .day-name {
    color: var(--primary);
  }
  .day:hover,
  .stop:not([data-chosen]) .stop-main:hover {
    background: var(--muted);
  }
  .day:focus-visible,
  .stop-main:focus-visible,
  .where a:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  .muted {
    color: var(--muted-foreground);
    font-size: var(--text-xs);
  }
  .stops {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    padding-bottom: 0.5rem;
  }
  .stop {
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    /* Under the map that stays in view above the list on a phone (`TripMapPane`). */
    scroll-margin-block: var(--trip-map-cover, 0.25rem) 0.25rem;
  }
  .stop[data-chosen] {
    border-color: var(--primary);
    background: color-mix(in oklab, var(--primary) 8%, transparent);
  }
  .number {
    display: inline-grid;
    flex: none;
    place-items: center;
    width: 1.5rem;
    height: 1.5rem;
    border-radius: 999px;
    background: var(--primary);
    color: var(--primary-foreground);
    font-size: var(--text-xs);
    font-weight: 600;
  }
  .stop[data-chosen] .number {
    background: var(--destructive);
  }
  .time {
    flex: none;
    width: 2.75rem;
    font-weight: 600;
  }
  .words {
    display: grid;
    min-width: 0;
  }
  .name {
    overflow-wrap: anywhere;
  }
  .leg {
    display: flex;
    gap: 0.25rem;
    align-items: center;
    margin-inline-start: 1.2rem;
    padding: 0.125rem 0 0.125rem 1.55rem;
    border-inline-start: 2px dotted var(--border);
    color: var(--muted-foreground);
    font-size: var(--text-xs);
  }
  .where {
    display: flex;
    flex-wrap: wrap;
    gap: 0 0.75rem;
    align-items: center;
    padding: 0 0.5rem 0.25rem 5.75rem;
  }
  .where a {
    display: inline-flex;
    align-items: center;
    min-height: 2.75rem;
    text-decoration: underline;
  }
</style>
