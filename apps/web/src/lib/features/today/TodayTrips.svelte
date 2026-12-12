<!--
  The trips of the hub of today, calm: one card for each trip under way or
  starting within a week, with the note of today, if the trip has one, and how
  much of its checklists is ticked. A card opens the trip, at today's note when
  there is one. Today's note without a title is named as the day of the trip it is.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { TodayTripItem } from '$lib/state/backend.ts';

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

  /** Today's note: its title, or today's day of the trip (`Day 3`, `3일차`). */
  function noteOf(trip: TodayTripItem, title: string): string {
    return (
      title ||
      (trip.daysUntilStart > 0
        ? m.trip_untitled_note()
        : m.trip_day_name({ day: 1 - trip.daysUntilStart }))
    );
  }
</script>

{#if trips.length > 0}
  <section class="grid min-w-0 grid-cols-1 gap-2" data-testid="today-hub-trips">
    <h3 class="text-sm font-semibold text-muted-foreground">{m.today_trip_title()}</h3>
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
            <span class="block w-full min-w-0 truncate font-medium">
              {trip.tripIcon || '✈️'}
              {trip.tripTitle || m.today_trip_untitled()}
            </span>
            <span class="block w-full min-w-0 truncate text-xs text-muted-foreground">
              {when(trip)} · {spaceOf(trip)}
            </span>
            {#if trip.todayNote}
              <span class="block w-full min-w-0 truncate text-sm" data-testid="today-trip-note">
                📝 {noteOf(trip, trip.todayNote.title)}{trip.todayNote.tasksTotal > 0
                  ? ` · ${String(trip.todayNote.tasksDone)}/${String(trip.todayNote.tasksTotal)}`
                  : ''}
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
