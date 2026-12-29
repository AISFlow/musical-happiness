<!--
  What the deck asks for over the next thirty days, folded until it is asked for: a bar for
  each day, how the cards have matured, and how much is likely still remembered. The bars
  are buttons: one is a tab stop, the arrows, Home and End go along them, and what the day
  picked has is said below them, so nothing here waits for a pointer to hover.

  It counts the whole deck. While only the due cards are read it says so and offers the rest.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDayLong, displayDayNumber } from '$lib/logic/format.ts';
  import {
    FORECAST_DAYS,
    forecastDeck,
    MATURE_STABILITY_DAYS,
    type ForecastDay,
  } from '$lib/logic/fsrs-forecast.ts';
  import type { FsrsCardView } from '$lib/state/fsrs-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { cardStateLabel } from './fsrs-labels.ts';

  interface Props {
    open: boolean;
    cards: readonly FsrsCardView[];
    /** How many cards the deck has: the server gives only so many at once. */
    total: number;
    /** Only the due cards were read. */
    dueOnly: boolean;
    ready: boolean;
    locale: string;
    timeZone: string;
    /** Asks for the whole deck. */
    onReadAll: () => void;
  }

  let {
    open = $bindable(),
    cards,
    total,
    dueOnly,
    ready,
    locale,
    timeZone,
    onReadAll,
  }: Props = $props();

  const uid = $props.id();
  let toggle = $state<HTMLElement | null>(null);
  let bars = $state<HTMLElement>();
  let picked = $state(0);
  let now = $state(Date.now());

  // A page left open past midnight moves on to the new day.
  $effect(() => {
    if (!open) return;
    now = Date.now();
    const timer = setInterval(() => {
      now = Date.now();
    }, 60_000);
    return () => {
      clearInterval(timer);
    };
  });

  const forecast = $derived(
    open && ready && !dueOnly ? forecastDeck(cards, now, timeZone) : undefined,
  );
  const pickedDay = $derived(forecast?.days[picked]);
  const highest = $derived(Math.max(1, ...(forecast?.days ?? []).map((day) => day.count)));
  const count = $derived(new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }));
  const percent = $derived(new Intl.NumberFormat(locale, { style: 'percent' }));

  const figures = $derived(
    forecast && [
      { id: 'backlog', name: m.fsrs_forecast_backlog(), value: count.format(forecast.backlog) },
      {
        id: 'scheduled',
        name: m.fsrs_forecast_scheduled(),
        value: count.format(forecast.scheduled),
      },
      {
        id: 'average',
        name: m.fsrs_forecast_average(),
        value: averageOf(forecast.dailyAverage),
      },
      {
        id: 'peak',
        name: m.fsrs_forecast_peak(),
        value: forecast.peak ? dayLine(forecast.peak) : '–',
      },
      { id: 'later', name: m.fsrs_forecast_later(), value: count.format(forecast.later) },
      {
        id: 'recall',
        name: m.fsrs_forecast_recall(),
        value: forecast.recall === null ? '–' : percent.format(forecast.recall),
      },
    ],
  );
  const stages = $derived(
    forecast && [
      { id: 'new', name: cardStateLabel('new'), cards: forecast.stages.new },
      { id: 'learning', name: cardStateLabel('learning'), cards: forecast.stages.learning },
      {
        id: 'young',
        name: m.fsrs_forecast_young({ days: MATURE_STABILITY_DAYS }),
        cards: forecast.stages.young,
      },
      {
        id: 'mature',
        name: m.fsrs_forecast_mature({ days: MATURE_STABILITY_DAYS }),
        cards: forecast.stages.mature,
      },
      { id: 'relearning', name: cardStateLabel('relearning'), cards: forecast.stages.relearning },
      { id: 'leeches', name: m.fsrs_forecast_leeches(), cards: forecast.leeches },
    ],
  );

  /** To a tenth; less than half of one is not told as nothing. */
  function averageOf(cards: number): string {
    return cards > 0 && cards < 0.05 ? `< ${count.format(0.1)}` : count.format(cards);
  }

  function dayLine({ dayOffset, date, count: due }: ForecastDay): string {
    const words = { day: displayDayLong(date, locale), count: count.format(due) };
    return dayOffset === 0 ? m.fsrs_forecast_today(words) : m.fsrs_forecast_day(words);
  }

  async function onkeydown(event: KeyboardEvent): Promise<void> {
    const steps: Partial<Record<string, number>> = {
      ArrowLeft: picked - 1,
      ArrowRight: picked + 1,
      Home: 0,
      End: FORECAST_DAYS,
    };
    const next = steps[event.key];
    if (next === undefined || event.metaKey || event.ctrlKey || event.altKey) return;
    event.preventDefault();
    picked = Math.min(Math.max(next, 0), FORECAST_DAYS);
    await tick();
    bars?.querySelector<HTMLElement>('[aria-pressed="true"]')?.focus();
  }
</script>

<section
  class="rounded-xl border bg-background p-3.5"
  aria-label={m.fsrs_forecast_title()}
  data-testid="fsrs-forecast-panel"
>
  <Button
    bind:ref={toggle}
    type="button"
    variant="ghost"
    size="sm"
    class="gap-1.5 roomy:min-h-touch"
    aria-expanded={open}
    aria-controls="{uid}-body"
    data-testid="fsrs-forecast-toggle"
    onclick={() => {
      open = !open;
    }}
  >
    <ChevronRightIcon
      class={['size-3.5 transition-transform', open && 'rotate-90']}
      aria-hidden="true"
    />
    {m.fsrs_forecast_title()}
  </Button>

  {#if open}
    <div id="{uid}-body" class="body" data-testid="fsrs-forecast-body">
      {#if dueOnly}
        <p class="text-xs text-muted-foreground" data-testid="fsrs-forecast-due-only">
          {m.fsrs_forecast_due_only()}
        </p>
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="self-start roomy:min-h-touch"
          data-testid="fsrs-forecast-read-all"
          onclick={() => {
            onReadAll();
            // This button goes with the note it stands by.
            toggle?.focus();
          }}
        >
          {m.fsrs_forecast_read_all()}
        </Button>
      {:else if !forecast}
        <p class="text-xs text-muted-foreground" role="status">{m.app_loading()}</p>
      {:else}
        <p class="text-xs text-muted-foreground" data-testid="fsrs-forecast-scope">
          {cards.length < total
            ? m.fsrs_forecast_cut({ loaded: cards.length, total })
            : m.fsrs_forecast_scope({ count: total })}
        </p>

        <div
          bind:this={bars}
          class="bars"
          role="toolbar"
          tabindex="-1"
          aria-label={m.fsrs_forecast_days()}
          onkeydown={(event) => void onkeydown(event)}
        >
          {#each forecast.days as day (day.dayOffset)}
            <button
              type="button"
              class="day"
              aria-pressed={day.dayOffset === picked}
              aria-label={dayLine(day)}
              tabindex={day.dayOffset === picked ? 0 : -1}
              data-testid="fsrs-forecast-day"
              data-day={day.dayOffset}
              data-count={day.count}
              onclick={() => {
                picked = day.dayOffset;
              }}
            >
              <span class="well">
                <span class="bar" style:--share={day.count / highest}></span>
              </span>
              <span class="number tabular-nums">{displayDayNumber(day.date, locale)}</span>
            </button>
          {/each}
        </div>
        <p
          class="text-sm font-medium text-foreground tabular-nums"
          aria-live="polite"
          data-testid="fsrs-forecast-detail"
        >
          {#if pickedDay}{dayLine(pickedDay)}{/if}
        </p>

        <dl class="figures">
          {#each figures ?? [] as figure (figure.id)}
            <div class="figure rounded-lg border">
              <dt class="text-xs text-muted-foreground">{figure.name}</dt>
              <dd
                class="text-sm font-semibold text-foreground tabular-nums"
                data-testid="fsrs-forecast-{figure.id}"
              >
                {figure.value}
              </dd>
            </div>
          {/each}
        </dl>
        <p class="text-xs text-muted-foreground" data-testid="fsrs-forecast-recall-note">
          {forecast.recall === null
            ? m.fsrs_forecast_recall_none()
            : m.fsrs_forecast_recall_note({ count: forecast.reviewed })}
        </p>

        <h3 id="{uid}-stages" class="text-xs font-medium text-foreground">
          {m.fsrs_forecast_stages()}
        </h3>
        <ul
          class="stages text-xs text-muted-foreground tabular-nums"
          aria-labelledby="{uid}-stages"
        >
          {#each stages ?? [] as stage (stage.id)}
            <li data-testid="fsrs-forecast-stage-{stage.id}">
              {stage.name}
              <span class="font-medium text-foreground">{count.format(stage.cards)}</span>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}
</section>

<style>
  .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
    gap: 0.75rem;
    padding-top: 0.75rem;
  }

  /* On a phone the days are wide enough for a finger and scroll; on a desk they fill the row. */
  .bars {
    display: flex;
    justify-self: stretch;
    gap: 2px;
    overflow-x: auto;
    overscroll-behavior-x: contain;
    padding: 3px;
    scrollbar-width: thin;
  }

  .day {
    display: grid;
    flex: 1 0 1.5rem;
    gap: 0.25rem;
    border-radius: 4px;
    color: var(--muted-foreground);
    text-align: center;
  }

  .day:hover {
    background: var(--muted);
  }

  .day:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 0;
  }

  .day[aria-pressed='true'] {
    background: var(--muted);
    color: var(--foreground);
    font-weight: 600;
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .well {
    display: flex;
    align-items: flex-end;
    justify-content: center;
    height: 5rem;
    border-bottom: 1px solid var(--border);
  }

  .bar {
    width: 70%;
    height: calc(var(--share) * 100%);
    border-radius: 3px 3px 0 0;
    background: var(--option-blue);
    box-shadow: inset 0 0 0 1px color-mix(in oklch, var(--foreground) 30%, transparent);
  }

  /* A day with one card is seen beside a day with hundreds. */
  .day:not([data-count='0']) .bar {
    min-height: 4px;
  }

  .number {
    font-size: 0.6875rem;
  }

  .figures {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    justify-self: stretch;
    gap: 0.5rem;
  }

  .figure {
    padding: 0.5rem 0.625rem;
  }

  .stages {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 1rem;
  }

  @media (min-width: 640px) {
    .figures {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }

  @media (pointer: coarse) {
    .day {
      flex-basis: 2rem;
    }
  }

  @media (forced-colors: active) {
    .bar {
      background: CanvasText;
    }
  }
</style>
