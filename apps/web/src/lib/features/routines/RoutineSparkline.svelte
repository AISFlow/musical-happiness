<!--
  A metric's last 30 or 90 days as a line in SVG (routine-grass.ts): its
  values, a gap where a day has none, the target dashed across, the average
  dotted, and in words under it the average, the target and the trend. The
  picture's name to a screen reader is those words.
-->
<script lang="ts">
  import TrendingDownIcon from '@lucide/svelte/icons/trending-down';
  import TrendingUpIcon from '@lucide/svelte/icons/trending-up';
  import MoveRightIcon from '@lucide/svelte/icons/move-right';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { sparkline } from '$lib/logic/routine-grass.ts';
  import type { RoutineView } from '$lib/state/routine-types.ts';

  import { amountText } from './routine-text.ts';

  interface Props {
    routine: RoutineView;
    today: string;
    locale: string;
  }

  let { routine, today, locale }: Props = $props();

  const HEIGHT = 64;
  const PAD = 6;
  const SPANS = [30, 90] as const;

  let span = $state<(typeof SPANS)[number]>(30);
  let width = $state(0);

  const line = $derived(
    sparkline(routine.logs, today, span, routine.targetValue, {
      width: Math.max(width, 120),
      height: HEIGHT,
      pad: PAD,
    }),
  );
  const trendWord = $derived(
    line.trend === 'up'
      ? m.routine_trend_up()
      : line.trend === 'down'
        ? m.routine_trend_down()
        : m.routine_trend_flat(),
  );
  const summary = $derived(
    line.logged === 0
      ? m.routine_sparkline_empty()
      : [
          m.routine_average({ value: amountText(line.average, routine.unit, locale) }),
          m.routine_target_line({ value: amountText(routine.targetValue, routine.unit, locale) }),
          trendWord,
        ].join(' · '),
  );
</script>

<div class="spark">
  <div class="head">
    <div class="spans" role="group" aria-label={m.routine_trend_span()}>
      {#each SPANS as days (days)}
        <button
          type="button"
          aria-pressed={span === days}
          data-testid="routine-span-{days}"
          onclick={() => {
            span = days;
          }}
        >
          {days === 30 ? m.routine_trend_30() : m.routine_trend_90()}
        </button>
      {/each}
    </div>
  </div>
  <div class="frame" bind:clientWidth={width}>
    <svg
      role="img"
      aria-label="{m.routine_sparkline_label({ title: routine.title, days: span })}: {summary}"
      width={Math.max(width, 120)}
      height={HEIGHT}
      data-testid="routine-sparkline"
    >
      <line
        class="target"
        x1={PAD}
        x2={Math.max(width, 120) - PAD}
        y1={line.targetY}
        y2={line.targetY}
      />
      {#if line.logged > 0}
        <line
          class="average"
          x1={PAD}
          x2={Math.max(width, 120) - PAD}
          y1={line.averageY}
          y2={line.averageY}
        />
        <path class="values" d={line.path} />
        {#if line.last}
          <circle class="last" cx={line.last.x} cy={line.last.y} r="3" />
        {/if}
      {/if}
    </svg>
  </div>
  <p class="summary" data-testid="routine-sparkline-summary">
    {#if line.logged > 0}
      {#if line.trend === 'up'}
        <TrendingUpIcon class="size-3.5" aria-hidden="true" />
      {:else if line.trend === 'down'}
        <TrendingDownIcon class="size-3.5" aria-hidden="true" />
      {:else}
        <MoveRightIcon class="size-3.5" aria-hidden="true" />
      {/if}
    {/if}
    <span>{summary}</span>
  </p>
</div>

<style>
  .spark {
    display: grid;
    gap: 0.25rem;
  }

  .head {
    display: flex;
    justify-content: flex-end;
  }

  .spans {
    display: inline-flex;
    padding: 2px;
    border: 1px solid var(--border);
    border-radius: 0.375rem;
  }

  .spans button {
    min-width: 2.75rem;
    min-height: 1.75rem;
    padding-inline: 0.5rem;
    border-radius: 0.25rem;
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }

  .spans button[aria-pressed='true'] {
    background: var(--hue-soft);
    color: var(--foreground);
    font-weight: 600;
  }

  .spans button:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .frame {
    min-width: 0;
    overflow: hidden;
  }

  svg {
    display: block;
  }

  .target {
    stroke: var(--muted-foreground);
    stroke-dasharray: 4 3;
    stroke-width: 1;
  }

  .average {
    stroke: var(--hue);
    stroke-dasharray: 1 3;
    stroke-opacity: 0.7;
    stroke-width: 1.5;
  }

  .values {
    fill: none;
    stroke: var(--hue);
    stroke-linecap: round;
    stroke-linejoin: round;
    stroke-width: 2;
  }

  .last {
    fill: var(--hue);
  }

  .summary {
    display: flex;
    align-items: center;
    gap: 0.375rem;
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }
</style>
