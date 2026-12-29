<!--
  The days a booking page has free slots on, each with how many, in a line that scrolls
  sideways and stays in sight over the slots: pressed, a day goes to its slots.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CalendarDate } from '$lib/logic/dates.ts';
  import { displayDay, displayWeekday } from '$lib/logic/format.ts';

  import type { DayOfSlots } from './booking-zones.ts';

  interface Props {
    days: readonly DayOfSlots[];
    locale: string;
    onjump: (day: CalendarDate) => void;
  }

  let { days, locale, onjump }: Props = $props();
</script>

<nav aria-label={m.book_days()} data-testid="booking-days">
  <ul role="list">
    {#each days as { day, slots } (day)}
      <li>
        <button
          type="button"
          data-testid="booking-day"
          onclick={() => {
            onjump(day);
          }}
        >
          <span class="weekday">{displayWeekday(day, locale)}</span>
          <span class="day">{displayDay(day, locale)}</span>
          <span class="open">{m.book_day_open({ count: String(slots.length) })}</span>
        </button>
      </li>
    {/each}
  </ul>
</nav>

<style>
  nav {
    position: sticky;
    inset-block-start: 0;
    z-index: 1;
    min-inline-size: 0;
    padding-block: 0.5rem;
    background: var(--background);
  }
  ul {
    display: flex;
    gap: 0.5rem;
    margin: 0;
    /* Room for the outline of the focus, which the scrolling would cut. */
    padding: 3px;
    overflow-x: auto;
    list-style: none;
  }
  li {
    flex: none;
  }
  button {
    display: grid;
    grid-template-columns: auto auto;
    gap: 0 0.375rem;
    min-block-size: 44px;
    padding: 0.375rem 0.875rem;
    border: 1px solid var(--border);
    border-radius: 999px;
    font-size: 0.8125rem;
    text-align: start;
    white-space: nowrap;
  }
  button:hover {
    background: var(--muted);
  }
  button:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  .weekday {
    color: var(--muted-foreground);
  }
  .day {
    font-weight: 500;
  }
  .open {
    grid-column: 1 / -1;
    color: var(--muted-foreground);
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }
</style>
