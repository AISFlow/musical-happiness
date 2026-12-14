<!--
  The trips of the hub of today, calm: one card for each trip under way or
  starting within a week, with the note of today, if the trip has one, and how
  much of its checklists is ticked. A card opens the trip, at today's note when
  there is one. Today's note without a title is named as the trip names it
  (`tripNoteName`): from the trip's first day, else by its place among the days.
-->
<script lang="ts">
  import FileTextIcon from '@lucide/svelte/icons/file-text';
  import PlaneIcon from '@lucide/svelte/icons/plane';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { addDays, parseCalendarDate } from '$lib/logic/dates.ts';
  import type { TodayTripItem, TodayTripNote } from '$lib/state/backend.ts';
  import { tripNoteName } from '$lib/state/trip-note-name.ts';

  interface Props {
    trips: readonly TodayTripItem[];
    /** The space a trip is in, as the hub names it. */
    spaceOf: (item: TodayTripItem) => string;
    onOpen: (item: TodayTripItem) => void;
  }

  let { trips, spaceOf, onOpen }: Props = $props();

  function when(trip: TodayTripItem): string {
    return trip.daysUntilStart > 0
      ? m.today_trip_starts_in({ days: trip.daysUntilStart })
      : m.today_trip_under_way({ day: 1 - trip.daysUntilStart });
  }

  /**
   * Today's note: its title, or its day of the trip (`Day 3`, `3일차`) as the trip
   * names it. Its day is today, `daysUntilStart` days before the trip's first.
   */
  function noteOf(trip: TodayTripItem, note: TodayTripNote): string {
    const start = parseCalendarDate(trip.startDate);
    const date = start && addDays(start, -trip.daysUntilStart);
    return tripNoteName(note.title, { place: note.place, date, tripStart: trip.startDate });
  }
</script>

{#if trips.length > 0}
  <section class="grid min-w-0 grid-cols-1 gap-2" data-testid="today-hub-trips">
    <h3 class="text-sm font-medium text-muted-foreground">{m.today_trip_title()}</h3>
    <ul class="grid grid-cols-1 gap-1.5">
      {#each trips as trip (trip.containerId)}
        <li class="min-w-0">
          <button
            type="button"
            class="flex w-full min-w-0 flex-col items-start gap-0.5 rounded-md border px-3 py-2 text-left hover:bg-accent/50 roomy:min-h-touch"
            data-testid="today-trip"
            onclick={() => {
              onOpen(trip);
            }}
          >
            <span class="flex w-full min-w-0 items-center gap-1.5 font-medium">
              {#if trip.tripIcon}
                <span class="shrink-0" aria-hidden="true">{trip.tripIcon}</span>
              {:else}
                <PlaneIcon class="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
              {/if}
              <span class="min-w-0 truncate">{trip.tripTitle || m.today_trip_untitled()}</span>
            </span>
            <span class="block w-full min-w-0 truncate text-xs text-muted-foreground">
              {when(trip)} · {spaceOf(trip)}
            </span>
            {#if trip.todayNote}
              <span
                class="flex w-full min-w-0 items-center gap-1.5 text-sm"
                data-testid="today-trip-note"
              >
                <FileTextIcon class="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
                <span class="min-w-0 truncate">
                  {noteOf(trip, trip.todayNote)}{trip.todayNote.tasksTotal > 0
                    ? ` · ${String(trip.todayNote.tasksDone)}/${String(trip.todayNote.tasksTotal)}`
                    : ''}
                </span>
              </span>
            {/if}
            {#if trip.tasksTotal > 0}
              <span
                class="block w-full min-w-0 truncate text-xs text-muted-foreground tabular-nums"
              >
                {m.today_trip_tasks({ done: trip.tasksDone, total: trip.tasksTotal })}
              </span>
            {/if}
          </button>
        </li>
      {/each}
    </ul>
  </section>
{/if}
