<!--
  The notes of a trip, in their order: the overview, a note a day and the Plan
  B, each with its day, the places it names and the way between them. A list
  down the side of a wide screen, a row of chips above the note on a narrower
  one. A day without a title is named in the reader's language. An editor adds
  a day after the last (the day after it, if it has one), untitled.
-->
<script lang="ts">
  import CalendarDaysIcon from '@lucide/svelte/icons/calendar-days';
  import ClipboardListIcon from '@lucide/svelte/icons/clipboard-list';
  import PlusIcon from '@lucide/svelte/icons/plus';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { addDays, parseCalendarDate } from '$lib/logic/dates.ts';
  import type { TripDaySummary, TripNote } from '$lib/state/trip-types.ts';

  import { km, noteName, shortDate } from './trip-format.ts';

  interface Props {
    notes: readonly TripNote[];
    days: readonly TripDaySummary[];
    /** The trip's first day, which an untitled day is counted from. */
    startDate: string | null | undefined;
    selected: string | undefined;
    onSelect: (noteId: string) => void;
    /** Adds a note of a day; none where the reader may not. */
    onAddDay?: ((draft: { dayDate?: string; after?: string }) => void) | undefined;
  }

  let { notes, days, startDate, selected, onSelect, onAddDay }: Props = $props();

  const dayOf = $derived(new Map(days.map((day) => [day.noteId, day])));

  /** The note's day, the places it names and their way, and its tasks, in a line. */
  function metaOf(note: TripNote, day: TripDaySummary | undefined): string {
    return [
      note.dayDate ? shortDate(note.dayDate) : '',
      day && day.placeCount > 0 ? m.trip_note_places({ count: day.placeCount }) : '',
      day && day.distanceKm > 0 ? km(day.distanceKm) : '',
      note.tasksTotal > 0 ? `☑ ${String(note.tasksDone)}/${String(note.tasksTotal)}` : '',
    ]
      .filter(Boolean)
      .join(' · ');
  }

  /** The day after the last day note, and the note it goes after. */
  function nextDay(): { dayDate?: string; after?: string } {
    const last = notes.filter((note) => note.sectionKind === 'day').at(-1);
    const date = last?.dayDate ? parseCalendarDate(last.dayDate) : undefined;
    return {
      ...(date ? { dayDate: addDays(date, 1) } : {}),
      ...(last ? { after: last.id } : {}),
    };
  }
</script>

<nav class="notes-nav" aria-label={m.trip_notes()} data-testid="trip-notes-nav">
  <ol class="notes-list">
    {#each notes as note (note.id)}
      {@const day = dayOf.get(note.id)}
      <li>
        <button
          type="button"
          class="note-item"
          aria-current={note.id === selected ? 'page' : undefined}
          data-testid="trip-note-item"
          data-section={note.sectionKind}
          onclick={() => {
            onSelect(note.id);
          }}
        >
          <span class="note-title">
            {#if note.sectionKind === 'overview'}
              <ClipboardListIcon
                class="size-3.5 shrink-0 text-muted-foreground"
                aria-hidden="true"
              />
            {:else if note.sectionKind === 'day'}
              <CalendarDaysIcon
                class="size-3.5 shrink-0 text-muted-foreground"
                aria-hidden="true"
              />
            {:else}
              <span class="plan-b-mark" aria-hidden="true">B</span>
            {/if}
            <span class="note-title-text">{noteName(note, notes, startDate)}</span>
          </span>
          <span class="note-meta">{metaOf(note, day)}</span>
        </button>
      </li>
    {/each}
  </ol>
  {#if onAddDay}
    <button
      type="button"
      class="note-add"
      data-testid="trip-note-add-day"
      onclick={() => {
        onAddDay(nextDay());
      }}
    >
      <PlusIcon class="size-4" aria-hidden="true" />
      {m.trip_note_add_day()}
    </button>
  {/if}
</nav>

<style>
  .notes-nav {
    display: flex;
    gap: 0.25rem;
    align-items: center;
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: thin;
    padding: 0.5rem;
  }
  .notes-list {
    display: flex;
    gap: 0.25rem;
    min-width: max-content;
  }
  .note-item {
    display: grid;
    gap: 0.125rem;
    min-height: 2.75rem;
    max-width: 16rem;
    padding: 0.375rem 0.75rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    text-align: start;
  }
  .note-item:hover {
    background: color-mix(in oklab, var(--accent) 50%, transparent);
  }
  .note-item[aria-current='page'] {
    border-color: var(--primary);
    background: var(--accent);
  }
  .note-item:focus-visible,
  .note-add:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  .note-title {
    display: inline-flex;
    gap: 0.375rem;
    align-items: center;
    min-width: 0;
    max-width: 100%;
    font-size: var(--text-sm);
    font-weight: 500;
  }
  .note-title-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .plan-b-mark {
    display: inline-grid;
    flex: none;
    place-items: center;
    width: 0.875rem;
    height: 0.875rem;
    border: 1.5px solid currentColor;
    border-radius: 0.25rem;
    color: var(--muted-foreground);
    font-size: 0.625rem;
    font-weight: 700;
    line-height: 1;
  }
  .note-meta {
    overflow: hidden;
    color: var(--muted-foreground);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .note-add {
    display: inline-flex;
    flex: none;
    gap: 0.25rem;
    align-items: center;
    min-height: 2.75rem;
    padding: 0 0.75rem;
    color: var(--muted-foreground);
    font-size: var(--text-sm);
    white-space: nowrap;
  }
  /* Down the side of wide screens (matching TripScreen's 90rem 3-pane breakpoint): one note a line. */
  @media (min-width: 90rem) {
    .notes-nav {
      flex-direction: column;
      align-items: stretch;
      overflow: auto;
      height: 100%;
    }
    .notes-list {
      flex-direction: column;
      min-width: 0;
    }
    .note-item {
      max-width: none;
      width: 100%;
      border-color: transparent;
    }
  }
</style>
