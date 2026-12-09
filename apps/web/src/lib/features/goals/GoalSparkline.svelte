<!--
  The progress of a goal over its latest check-ins, drawn as a line in plain SVG
  (`sparkline` in goal-view.ts): one image with its own text, the first and the
  last progress in words, for a reader who does not see it.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { historyEnds, sparkline, toneOf } from '$lib/logic/goal-view.ts';
  import type { GoalProgressPoint } from '$lib/state/goal-types.ts';

  let { history }: { history: readonly GoalProgressPoint[] } = $props();

  const WIDTH = 240;
  const HEIGHT = 56;
  const PAD = 6;

  const uid = $props.id();
  const line = $derived(sparkline(history, WIDTH, HEIGHT, PAD));
  const ends = $derived(historyEnds(history));
  const label = $derived(
    ends
      ? m.goals_sparkline_label({ count: history.length, first: ends.first, last: ends.last })
      : m.goals_sparkline_empty(),
  );
</script>

<figure class="sparkline" data-testid="goal-sparkline">
  <svg viewBox="0 0 {WIDTH} {HEIGHT}" role="img" aria-labelledby="{uid}-label">
    <title id="{uid}-label">{label}</title>
    <line class="axis" x1={PAD} x2={WIDTH - PAD} y1={HEIGHT - PAD} y2={HEIGHT - PAD} />
    {#if line.points.length > 1}
      <path class="trend" d={line.path} />
    {/if}
    {#each line.points as point, index (index)}
      <circle class="dot" data-tone={toneOf(point.status)} cx={point.x} cy={point.y} r="3" />
    {/each}
  </svg>
  {#if !ends}
    <figcaption>{label}</figcaption>
  {/if}
</figure>

<style>
  .sparkline {
    margin: 0;
    display: grid;
    gap: 0.25rem;
  }
  svg {
    width: 100%;
    max-width: 20rem;
    height: auto;
    overflow: visible;
  }
  .axis {
    stroke: var(--border);
    stroke-width: 1;
  }
  .trend {
    fill: none;
    stroke: var(--primary);
    stroke-width: 2;
    stroke-linejoin: round;
    stroke-linecap: round;
    vector-effect: non-scaling-stroke;
  }
  .dot {
    stroke: var(--background);
    stroke-width: 1.5;
    vector-effect: non-scaling-stroke;
  }
  .dot[data-tone='green'] {
    fill: var(--option-green);
  }
  .dot[data-tone='yellow'] {
    fill: var(--option-yellow);
  }
  .dot[data-tone='red'] {
    fill: var(--option-red);
  }
  .dot[data-tone='blue'] {
    fill: var(--option-blue);
  }
  figcaption {
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
</style>
