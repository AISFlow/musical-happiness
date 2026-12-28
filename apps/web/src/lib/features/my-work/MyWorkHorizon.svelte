<!--
  The two weeks ahead over the list: what is late, then a day each, with how many cards are due
  and a bar beside the busiest day. Pressed, one narrows the list to its cards; pressed again,
  the list is whole. Tab stops here once, and the arrows go from day to day.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDayLong, displayDayNumber, displayWeekday } from '$lib/logic/format.ts';
  import type { HorizonKey } from '$lib/logic/my-work-horizon.ts';

  import type { MyWorkView } from './my-work-view.svelte.ts';

  let { view, locale }: { view: MyWorkView; locale: string } = $props();

  let bar = $state<HTMLElement>();
  /** Where the focus was last, for Tab to come back to. */
  let last = $state<HorizonKey>();

  const cells = $derived(
    view.horizon.map(({ key, count, share }) => {
      const words = { key, count, share, late: key === 'overdue' && count > 0 };
      if (key === 'overdue') {
        return { ...words, name: m.my_work_overdue(), day: '', long: m.my_work_overdue() };
      }
      const long = displayDayLong(key, locale);
      const day = displayDayNumber(key, locale);
      const isToday = key === view.reader.today;
      const name = isToday ? m.today_move_today() : displayWeekday(key, locale);
      return { ...words, name, day, long: isToday ? `${name}, ${long}` : long };
    }),
  );
  const stop = $derived(cells.find(({ key }) => key === last)?.key ?? view.due ?? cells[0]?.key);

  function go(event: KeyboardEvent): void {
    const buttons = [...(bar?.querySelectorAll('button') ?? [])];
    const at = buttons.findIndex((button) => button === document.activeElement);
    const to = { ArrowLeft: at - 1, ArrowRight: at + 1, Home: 0, End: buttons.length - 1 }[
      event.key
    ];
    if (at < 0 || to === undefined) return;
    event.preventDefault();
    buttons[to]?.focus();
  }
</script>

<div
  class="horizon"
  role="toolbar"
  tabindex="-1"
  aria-label={m.my_work_horizon()}
  data-testid="my-work-horizon"
  bind:this={bar}
  onkeydown={go}
>
  {#each cells as { key, count, share, late, name, day, long } (key)}
    <button
      type="button"
      class="cell roomy:min-h-touch"
      class:late
      class:none={count === 0}
      tabindex={key === stop ? 0 : -1}
      aria-pressed={key === view.due}
      aria-label={m.my_work_horizon_day({ day: long, count })}
      data-due={key}
      onfocus={() => {
        last = key;
      }}
      onclick={() => {
        view.onlyDue(key);
      }}
    >
      <span class="name">{name} {day}</span>
      <span class="count">{count}</span>
      <span class="track"><span style:width="{share * 100}%"></span></span>
    </button>
  {/each}
</div>

<style>
  .horizon {
    display: grid;
    grid-auto-columns: minmax(max-content, 1fr);
    grid-auto-flow: column;
    gap: 0.25rem;
    overflow-x: auto;
    overscroll-behavior-x: contain;
    scroll-snap-type: x proximity;
    scrollbar-width: thin;
    /* For the ring of what has the focus, which the scrolling would cut. */
    padding: 3px;
    margin: -3px;
    scroll-padding-inline: 3px;
  }

  .cell {
    display: grid;
    gap: 0.125rem;
    min-width: 4rem;
    padding: 0.375rem 0.5rem;
    border: 1px solid var(--border);
    border-radius: 0.5rem;
    background: var(--background);
    text-align: start;
    scroll-snap-align: start;
  }

  .cell:hover {
    background: var(--muted);
  }

  .cell:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .cell[aria-pressed='true'] {
    border-color: var(--primary);
    background: color-mix(in oklab, var(--primary) 12%, transparent);
  }

  .name {
    color: var(--muted-foreground);
    font-size: 0.75rem;
    white-space: nowrap;
  }

  .count {
    font-size: 1rem;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    line-height: 1.2;
  }

  .none .count {
    color: var(--muted-foreground);
    font-weight: 400;
  }

  .late .count {
    color: var(--destructive);
  }

  .track {
    overflow: hidden;
    height: 0.1875rem;
    border-radius: 9999px;
    background: var(--muted);
  }

  .track span {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--primary);
  }

  .late .track span {
    background: var(--destructive);
  }
</style>
