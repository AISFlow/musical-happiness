<!--
  The notes of a trip, in their order: the overview, a note a day and the Plan
  B, each with its day, the places it names and the way between them. A list
  down the side of a wide screen, a row of chips above the note on a narrower
  one. A day without a title is named in the reader's language. Today's day
  says so, and is a press away while another note is open; a note with tasks
  says how many are done. An editor adds a day after the last (the day after
  it, if it has one), untitled.
-->
<script lang="ts">
  import CalendarDaysIcon from '@lucide/svelte/icons/calendar-days';
  import ClipboardListIcon from '@lucide/svelte/icons/clipboard-list';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import { tick } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { addDays, parseCalendarDate } from '$lib/logic/dates.ts';
  import type { TripDaySummary, TripNote } from '$lib/state/trip-types.ts';

  import { km, noteName, shortDate } from './trip-format.ts';

  interface Props {
    notes: readonly TripNote[];
    days: readonly TripDaySummary[];
    /** The trip's first day, which an untitled day is counted from. */
    startDate: string | null | undefined;
    /** The reader's today, `YYYY-MM-DD`. */
    today: string;
    selected: string | undefined;
    onSelect: (noteId: string) => void;
    /** Adds a note of a day; none where the reader may not. */
    onAddDay?: ((draft: { dayDate?: string; after?: string }) => void) | undefined;
  }

  let { notes, days, startDate, today, selected, onSelect, onAddDay }: Props = $props();

  let nav = $state<HTMLElement | null>(null);

  const dayOf = $derived(new Map(days.map((day) => [day.noteId, day])));
  const isToday = (note: TripNote): boolean => note.sectionKind === 'day' && note.dayDate === today;
  /** Today's note, to go to: none on a day off the trip, or while a note of today is open. */
  const elsewhere = $derived(
    notes.some((note) => note.id === selected && isToday(note)) ? undefined : notes.find(isToday),
  );

  /**
   * The button goes once today's note is open: the focus goes on to that note, which
   * scrolls to it. Once the button is gone, as the notes move up into its room.
   */
  async function jumpToToday(note: TripNote): Promise<void> {
    onSelect(note.id);
    await tick();
    const item = nav?.querySelector<HTMLElement>('[data-today]');
    if (!item) return;
    item.focus();
    reveal(item);
  }

  /** Along a row Chromium leaves a note with the focus cut off, down to a few pixels of it. */
  function reveal(item: HTMLElement): void {
    item.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }

  /** The note's day, the places it names and their way, in a line. */
  function metaOf(note: TripNote, day: TripDaySummary | undefined): string {
    return [
      note.dayDate ? shortDate(note.dayDate) : '',
      day && day.placeCount > 0 ? m.trip_note_places({ count: day.placeCount }) : '',
      day && day.distanceKm > 0 ? km(day.distanceKm) : '',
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

<nav bind:this={nav} class="notes-nav" aria-label={m.trip_notes()} data-testid="trip-notes-nav">
  {#if elsewhere}
    {@const note = elsewhere}
    <button
      type="button"
      class="note-jump"
      data-testid="trip-jump-today"
      onclick={() => void jumpToToday(note)}
    >
      <CalendarDaysIcon class="size-4" aria-hidden="true" />
      {m.trip_jump_today()}
    </button>
  {/if}
  <div class="notes-scroll">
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
            data-today={isToday(note) ? '' : undefined}
            onfocus={({ currentTarget }) => {
              // By the keys only: scrolled as it is pressed, the note would leave the pointer.
              if (currentTarget.matches(':focus-visible')) reveal(currentTarget);
            }}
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
              {#if isToday(note)}
                <span class="note-today" data-testid="trip-note-today">{m.trip_today()}</span>
              {/if}
            </span>
            <span class="note-foot">
              <span class="note-meta">{metaOf(note, day)}</span>
              {#if note.tasksTotal > 0}
                <span
                  class="note-tasks"
                  data-testid="trip-note-tasks"
                  data-done={note.tasksDone >= note.tasksTotal ? '' : undefined}
                >
                  <span aria-hidden="true">☑ {note.tasksDone}/{note.tasksTotal}</span>
                  <span class="sr-only">
                    {m.trip_note_tasks({ done: note.tasksDone, total: note.tasksTotal })}
                  </span>
                </span>
              {/if}
            </span>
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
  </div>
</nav>

<style>
  .notes-nav {
    display: flex;
    flex-wrap: wrap;
    min-width: 0;
    min-height: 0;
  }
  /*
   * Beside the jump to today, which covers no note as they scroll; under it where the
   * room beside it would be less than a note.
   */
  .notes-scroll {
    display: flex;
    flex: 1 1 14.5rem;
    gap: 0.25rem;
    align-items: center;
    min-width: 0;
    min-height: 0;
    overflow-x: auto;
    scrollbar-width: thin;
    padding: 0.5rem;
    /* Room for the ring of a note scrolled to the edge. */
    scroll-padding: 0.5rem;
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
  .note-jump:focus-visible,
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
  .note-today,
  .note-tasks {
    flex: none;
    padding: 0 0.375rem;
    border-radius: 999px;
    background: var(--muted);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .note-tasks {
    /* Holds its words for a screen reader, or the row that scrolls does not clip them. */
    position: relative;
  }
  .note-today,
  .note-tasks[data-done] {
    background: color-mix(in oklab, var(--primary) 12%, transparent);
    color: var(--primary);
  }
  .note-foot {
    display: flex;
    gap: 0.375rem;
    align-items: center;
    min-width: 0;
  }
  .note-meta {
    min-width: 0;
    overflow: hidden;
    color: var(--muted-foreground);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .note-jump {
    display: inline-flex;
    flex: none;
    gap: 0.375rem;
    align-items: center;
    justify-content: center;
    min-height: 2.75rem;
    margin-block: 0.5rem;
    margin-inline-start: 0.5rem;
    padding: 0 0.75rem;
    border: 1px solid var(--primary);
    border-radius: var(--radius-md);
    color: var(--primary);
    font-size: var(--text-sm);
    font-weight: 500;
    white-space: nowrap;
  }
  .note-jump:hover {
    background: var(--accent);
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
      flex-flow: column nowrap;
      height: 100%;
    }
    .notes-scroll {
      flex: 1;
      flex-direction: column;
      align-items: stretch;
      overflow: auto;
    }
    .notes-list {
      flex-direction: column;
      min-width: 0;
    }
    .note-jump {
      margin: 0.5rem 0.5rem 0;
    }
    .note-item {
      max-width: none;
      width: 100%;
      border-color: transparent;
    }
  }
</style>
