<!--
  A routine's grass: the 53 ISO weeks to today, a column a week and Monday on
  top, each day shaded by its level (routine-grass.ts), in SVG. A grid to
  the keyboard: one day takes the focus (today at first), the arrows move a
  day or a week, Home and End go to the first and the last day, and Enter
  opens a day the reader may still write. Pointing at a day or focusing it
  shows its date, value and note above it; the same words are the day's name
  to a screen reader. Narrower than the year, it scrolls, today in view.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { addDays, isWritable } from '$lib/logic/routine-days.ts';
  import {
    GRASS_WEEKS,
    grassCells,
    grassLevel,
    monthStarts,
    type GrassCell,
  } from '$lib/logic/routine-grass.ts';
  import type { RoutineLog, RoutineView } from '$lib/state/routine-types.ts';

  import { dateText, dayLine, dayState } from './routine-text.ts';

  interface Props {
    routine: RoutineView;
    today: string;
    locale: string;
    /** Opens a day the reader may write (today and the 13 before). */
    onPick?: ((date: string, from: SVGElement) => void) | undefined;
  }

  let { routine, today, locale, onPick }: Props = $props();

  const LABEL = 28;
  const TOP = 16;
  const GAP = 2;

  let width = $state(0);
  let scroller = $state<HTMLElement | undefined>();
  let host = $state<HTMLElement | undefined>();
  let grid = $state<SVGSVGElement | undefined>();
  let active = $state<string | undefined>();
  let tip = $state<{ date: string; x: number; y: number; below: boolean } | undefined>();

  const cells = $derived(grassCells(today));
  const first = $derived(cells[0]?.date ?? today);
  const focused = $derived(active && active >= first && active <= today ? active : today);
  const rows = $derived.by(() => {
    const grouped: GrassCell[][] = [[], [], [], [], [], [], []];
    for (const item of cells) {
      if (!item.future) grouped[item.weekday]?.push(item);
    }
    return grouped;
  });
  const days = $derived(new Map(routine.logs.map((log) => [log.date, log])));
  const cell = $derived(Math.max(8, Math.min(14, Math.floor((width - LABEL) / GRASS_WEEKS) - GAP)));
  const pitch = $derived(cell + GAP);
  const svgWidth = $derived(LABEL + GRASS_WEEKS * pitch);
  const svgHeight = $derived(TOP + 7 * pitch);
  const months = $derived.by(() => {
    const shown: { week: number; label: string }[] = [];
    for (const start of monthStarts(cells)) {
      if (shown.length && start.week - (shown.at(-1)?.week ?? 0) < 3) continue;
      const label = new Intl.DateTimeFormat(locale, { month: 'short', timeZone: 'UTC' }).format(
        new Date(Date.UTC(2001, start.month - 1, 1)),
      );
      shown.push({ week: start.week, label });
    }
    return shown;
  });
  const weekdays = $derived(
    [0, 2, 4].map((row) => ({
      row,
      label: new Intl.DateTimeFormat(locale, { weekday: 'short', timeZone: 'UTC' }).format(
        new Date(Date.UTC(2001, 0, 1 + row)),
      ),
    })),
  );

  // Today in view once the width is known, and again for another routine's year.
  $effect(() => {
    if (scroller && svgWidth) scroller.scrollLeft = scroller.scrollWidth;
  });

  const level = (log: RoutineLog | undefined) =>
    grassLevel(routine.kind, routine.targetValue, log?.value ?? 0);

  function show(date: string, target: Element): void {
    if (!host) return;
    const box = target.getBoundingClientRect();
    const frame = host.getBoundingClientRect();
    const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
    const edge = Math.min(8 * rem, frame.width / 2);
    const x = Math.min(Math.max(box.left - frame.left + box.width / 2, edge), frame.width - edge);
    const below = box.top - frame.top < 44;
    tip = { date, x, y: below ? box.bottom - frame.top : box.top - frame.top, below };
  }

  async function move(date: string): Promise<void> {
    const next = date < first ? first : date > today ? today : date;
    active = next;
    await tick();
    const target = grid?.querySelector<SVGElement>(`[data-date="${next}"]`);
    target?.focus();
    if (target) show(next, target);
  }

  function onkeydown(event: KeyboardEvent & { currentTarget: SVGRectElement }): void {
    const steps: Record<string, number> = {
      ArrowLeft: -7,
      ArrowRight: 7,
      ArrowUp: -1,
      ArrowDown: 1,
    };
    if (event.key in steps) void move(addDays(focused, steps[event.key] ?? 0));
    else if (event.key === 'Home') void move(first);
    else if (event.key === 'End') void move(today);
    else if ((event.key === 'Enter' || event.key === ' ') && onPick && isWritable(focused, today)) {
      onPick(focused, event.currentTarget);
    } else return;
    event.preventDefault();
  }
</script>

<div class="grass" bind:this={host}>
  <div class="scroller" bind:this={scroller} bind:clientWidth={width}>
    <svg
      bind:this={grid}
      role="grid"
      aria-label={m.routine_grass_label({ title: routine.title })}
      width={svgWidth}
      height={svgHeight}
      viewBox="0 0 {svgWidth} {svgHeight}"
      data-testid="routine-grass"
      tabindex="-1"
      onpointerleave={() => {
        tip = undefined;
      }}
    >
      <g aria-hidden="true" class="labels">
        {#each months as month (month.week)}
          <text x={LABEL + month.week * pitch} y={TOP - 5}>{month.label}</text>
        {/each}
        {#each weekdays as day (day.row)}
          <text x={0} y={TOP + day.row * pitch + cell - 1}>{day.label}</text>
        {/each}
      </g>
      {#each rows as rowCells, row (row)}
        <g role="row">
          {#each rowCells as day (day.date)}
            {@const log = days.get(day.date)}
            {@const writable = Boolean(onPick && isWritable(day.date, today))}
            <rect
              role="gridcell"
              class="l{level(log)}"
              class:today={day.date === today}
              data-date={day.date}
              data-level={level(log)}
              data-writable={writable ? '' : undefined}
              x={LABEL + day.week * pitch}
              y={TOP + row * pitch}
              width={cell}
              height={cell}
              rx="2"
              tabindex={day.date === focused ? 0 : -1}
              aria-label={dayLine(routine, day.date, log, locale)}
              aria-selected={day.date === focused}
              {onkeydown}
              onpointerenter={(event) => {
                show(day.date, event.currentTarget);
              }}
              onfocus={(event) => {
                active = day.date;
                show(day.date, event.currentTarget);
              }}
              onblur={() => {
                tip = undefined;
              }}
              onclick={(event) => {
                active = day.date;
                if (writable && onPick) onPick(day.date, event.currentTarget);
              }}
            />
          {/each}
        </g>
      {/each}
    </svg>
  </div>
  {#if tip}
    {@const log = days.get(tip.date)}
    <div
      class="tip"
      class:below={tip.below}
      style:left="{tip.x}px"
      style:top="{tip.y}px"
      aria-hidden="true"
      data-testid="routine-grass-tip"
    >
      <strong>{dateText(tip.date, locale)}</strong>
      <span>{dayState(routine, log, locale)}{log?.note ? ` · ${log.note}` : ''}</span>
    </div>
  {/if}
  <div class="legend" aria-hidden="true">
    <span>{m.routine_grass_legend_less()}</span>
    {#each [0, 1, 2, 3, 4] as step (step)}
      <svg width="10" height="10" viewBox="0 0 10 10">
        <rect class="l{step}" width="10" height="10" rx="2" />
      </svg>
    {/each}
    <span>{m.routine_grass_legend_more()}</span>
  </div>
</div>

<style>
  .grass {
    position: relative;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    min-width: 0;
    gap: 0.375rem;
  }

  .scroller {
    overflow-x: auto;
    overscroll-behavior-x: contain;
    scrollbar-width: thin;
  }

  svg:focus {
    outline: none;
  }

  .labels text {
    fill: var(--muted-foreground);
    font-size: 9px;
  }

  rect {
    cursor: default;
    outline: none;
  }

  rect[data-writable] {
    cursor: pointer;
  }

  rect.today {
    stroke: var(--foreground);
    stroke-width: 1;
  }

  /* After `.today`, which is as specific: today is the grid's tab stop and shows the ring too. */
  rect:focus-visible {
    stroke: var(--ring);
    stroke-width: 2;
  }

  .l0 {
    fill: var(--grass-empty);
  }

  .l1 {
    fill: var(--grass-1);
  }

  .l2 {
    fill: var(--grass-2);
  }

  .l3 {
    fill: var(--grass-3);
  }

  .l4 {
    fill: var(--grass-4);
  }

  .tip {
    position: absolute;
    z-index: 10;
    display: grid;
    max-width: min(16rem, 100%);
    padding: 0.375rem 0.5rem;
    border: 1px solid var(--border);
    border-radius: 0.375rem;
    background: var(--popover);
    color: var(--popover-foreground);
    font-size: 0.75rem;
    line-height: 1.3;
    pointer-events: none;
    box-shadow: 0 2px 8px color-mix(in oklab, var(--foreground) 12%, transparent);
    transform: translate(-50%, calc(-100% - 6px));
  }

  .tip.below {
    transform: translate(-50%, 6px);
  }

  .tip span {
    overflow-wrap: anywhere;
    color: var(--muted-foreground);
  }

  .legend {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 3px;
    color: var(--muted-foreground);
    font-size: 0.6875rem;
  }

  .legend span {
    margin-inline: 0.25rem;
  }
</style>
