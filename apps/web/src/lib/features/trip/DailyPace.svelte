<!--
  What each day of the trip cost, as a strip of bars against a day's part of the budget (the
  dashed line), and what the days so far cost on average. A day over its part has its own
  colour and says so in its name. A day with expenses is pressed for them: the list is
  narrowed to that day, and pressed again to all.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { DailyPace, DaySpend } from '$lib/logic/trip-budget.ts';
  import { formatMoney } from '$lib/logic/trip-settle.ts';

  import { shortDate } from './trip-format.ts';

  interface Props {
    pace: DailyPace;
    /** The days with expenses, those without a rate too. */
    paidDays: ReadonlySet<string>;
    /** The home currency, which the sums are in. */
    currency: string;
    locale: string;
    /** The day the list is narrowed to; empty for none. */
    day: string;
    onDay: (day: string) => void;
  }

  let { pace, paidDays, currency, locale, day, onDay }: Props = $props();

  const money = (minor: number): string => formatMoney(minor, currency, locale);
  /** A day with what it cost, as far as that is known. */
  const told = ({ day: date, spentMinor, cost }: DaySpend): string =>
    [
      shortDate(date),
      cost === 'unconverted' ? m.trip_pace_unknown() : cost === 'known' ? money(spentMinor) : '',
    ]
      .filter(Boolean)
      .join(': ');
  const words = $derived(
    [
      pace.averageMinor === undefined
        ? ''
        : m.trip_pace_average({ amount: money(pace.averageMinor) }),
      pace.targetMinor === undefined ? '' : m.trip_pace_target({ amount: money(pace.targetMinor) }),
      pace.outsideMinor > 0 ? m.trip_pace_outside_sum({ amount: money(pace.outsideMinor) }) : '',
    ]
      .filter(Boolean)
      .join(' · '),
  );
</script>

<div class="pace" data-testid="trip-pace">
  {#if words}<p class="muted" data-testid="trip-pace-words">{words}</p>{/if}
  <ul class="strip" aria-label={m.trip_pace_title()} style:--target={pace.targetPart}>
    {#each pace.days as one (one.day)}
      <li class="day" data-over={one.over ? '' : undefined} data-testid="trip-pace-day">
        {#snippet bar()}
          <span class="column" aria-hidden="true">
            {#if pace.targetPart > 0 && !one.outside}<span class="target"></span>{/if}
            {#if one.cost === 'unconverted'}
              <span class="unknown" data-testid="trip-pace-unknown">?</span>
            {:else}
              <span class="bar" class:outside={one.outside} style:--part={one.part}></span>
            {/if}
          </span>
          <span aria-hidden="true">{shortDate(one.day)}</span>
        {/snippet}
        {#if paidDays.has(one.day)}
          <button
            type="button"
            aria-pressed={day === one.day}
            aria-label={[
              told(one),
              one.over ? m.trip_pace_over() : one.outside ? m.trip_pace_outside() : '',
            ]
              .filter(Boolean)
              .join(', ')}
            onclick={() => {
              onDay(one.day);
            }}
          >
            {@render bar()}
          </button>
        {:else}
          <span class="empty">
            {@render bar()}
            <span class="sr-only">{shortDate(one.day)}: {money(0)}</span>
          </span>
        {/if}
      </li>
    {/each}
  </ul>
</div>

<style>
  .pace {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.5rem;
  }
  .muted {
    color: var(--muted-foreground);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }
  .strip {
    display: flex;
    overflow-x: auto;
    overscroll-behavior-x: contain;
    padding-block: 2px;
  }
  .day {
    flex: 1 0 2.75rem;
    max-width: 4rem;
  }
  .day button,
  .empty {
    display: grid;
    gap: 0.25rem;
    width: 100%;
    padding-block: 0.25rem;
    border-radius: var(--radius-md);
    color: var(--muted-foreground);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
    text-align: center;
  }
  .day button:hover {
    background: var(--muted);
  }
  .day button[aria-pressed='true'] {
    background: color-mix(in oklab, var(--primary) 12%, transparent);
    color: var(--primary);
    font-weight: 600;
  }
  .day button:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  .column {
    position: relative;
    display: flex;
    align-items: flex-end;
    justify-content: center;
    height: 4rem;
    border-bottom: 1px solid var(--border);
  }
  .bar {
    width: 1.25rem;
    height: calc(var(--part) * 100%);
    border-radius: 0.1875rem 0.1875rem 0 0;
    background: var(--chart-3);
  }
  .day[data-over] .bar {
    background: var(--destructive);
  }
  .bar.outside {
    background: var(--chart-2);
  }
  .unknown {
    font-size: var(--text-sm);
    font-weight: 600;
  }
  .target {
    position: absolute;
    inset-inline: 0;
    bottom: calc(var(--target) * 100%);
    border-top: 1px dashed var(--muted-foreground);
  }
  @media (forced-colors: active) {
    .bar,
    .day[data-over] .bar,
    .bar.outside {
      forced-color-adjust: none;
      background: CanvasText;
    }
  }
</style>
