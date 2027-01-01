<!--
  One routine of the reader's: its name and streak, the longest run of days and
  how much of the last 30 days' target was met, today's check in one tap
  (a habit) or a stepper (a metric), a place in today's plan and a focus on it
  (`loop`), the last 14 days to fill in or note (each opens the day:
  `onPickDay`), how steady the last 12 weeks were, its grass of the year and,
  for a metric, its line of the last 30 or 90 days. In a shared workspace, how many of the
  team do it. Whatever is tapped shows at once (`RoutinesStore.setDay`).
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';
  import FlameIcon from '@lucide/svelte/icons/flame';
  import MinusIcon from '@lucide/svelte/icons/minus';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import UsersIcon from '@lucide/svelte/icons/users';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { dateOfInstant } from '$lib/logic/dates.ts';
  import { addDays, BACKFILL_DAYS, isDone } from '$lib/logic/routine-days.ts';
  import { bestDayRun, completionRate } from '$lib/logic/routine-consistency.ts';
  import { grassLevel } from '$lib/logic/routine-grass.ts';
  import type { RoutineView } from '$lib/state/routine-types.ts';

  import GrassHeatmap from './GrassHeatmap.svelte';
  import RoutineSparkline from './RoutineSparkline.svelte';
  import RoutineConsistency from './RoutineConsistency.svelte';
  import RoutineLoopActions from './RoutineLoopActions.svelte';
  import { amountText, dayLine, weekProgressText } from './routine-text.ts';
  import { stepOf, valueText } from './routine-view.ts';
  import type { RoutinesStore } from './routines.svelte.ts';

  interface Props {
    store: RoutinesStore;
    routine: RoutineView;
    today: string;
    locale: string;
    /** Of the reader's clock, for the day the routine was made. */
    timeZone: string;
    onEdit: (routine: RoutineView, from: HTMLElement) => void;
    onPickDay: (routine: RoutineView, date: string, from?: HTMLElement | SVGElement) => void;
    /** Today's plan (`planning`: waiting for its turn at it) and the focus timer, where there are. */
    loop?:
      | {
          readonly planned: boolean;
          readonly planning: boolean;
          onPlan: () => void;
          onFocus: () => void;
        }
      | undefined;
  }

  let { store, routine, today, locale, timeZone, onEdit, onPickDay, loop }: Props = $props();

  const todayValue = $derived(routine.todayLog?.value ?? 0);
  const doneToday = $derived(isDone(routine.kind, routine.targetValue, todayValue));
  const step = $derived(stepOf(routine.targetValue));
  const run = $derived(bestDayRun(routine, today));
  const madeOn = $derived(dateOfInstant(routine.createdAt, timeZone));
  const rate = $derived(completionRate(routine, today, madeOn));
  const recent = $derived(
    Array.from({ length: BACKFILL_DAYS }, (_, back) => addDays(today, back - BACKFILL_DAYS + 1)),
  );
  const logs = $derived(new Map(routine.logs.map((log) => [log.date, log])));

  function setToday(value: number): void {
    const bounded = Math.min(1_000_000, Math.max(0, Math.round(value * 100) / 100));
    void store.setDay(routine.id, today, bounded);
  }
</script>

<article
  class="card"
  data-hue={routine.color}
  data-testid="routine-card"
  data-routine-id={routine.id}
  aria-labelledby="routine-{routine.id}-title"
>
  <header>
    <span class="icon" aria-hidden="true">{routine.icon || '•'}</span>
    <div class="name">
      <h3 id="routine-{routine.id}-title">{routine.title}</h3>
      <p class="stats">
        <span class="streak" data-testid="routine-streak">
          <FlameIcon class="size-3.5" aria-hidden="true" />
          {m.routine_streak({ count: routine.currentWeeklyStreak })}
        </span>
        <span>{m.routine_best({ count: routine.bestWeeklyStreak })}</span>
        <span data-testid="routine-week">
          {weekProgressText(routine.thisWeekDone, routine.targetDaysPerWeek)}
        </span>
        {#if run > 0}
          <span data-testid="routine-best-run">{m.routine_best_run({ count: run })}</span>
        {/if}
        {#if rate !== undefined}
          <span data-testid="routine-rate">{m.routine_rate({ percent: rate })}</span>
        {/if}
      </p>
    </div>
    {#if routine.canEdit}
      <IconButton
        label={m.routine_edit_named({ title: routine.title })}
        data-testid="routine-edit"
        onclick={(event: MouseEvent & { currentTarget: HTMLButtonElement }) => {
          onEdit(routine, event.currentTarget);
        }}
      >
        <PencilIcon />
      </IconButton>
    {/if}
  </header>

  {#if routine.kind === 'check'}
    <button
      type="button"
      class="check"
      aria-pressed={doneToday}
      data-testid="routine-check"
      onclick={() => {
        setToday(doneToday ? 0 : 1);
      }}
    >
      <CheckIcon class="size-5" aria-hidden="true" />
      <span>{doneToday ? m.routine_checked() : m.routine_unchecked()}</span>
      <span class="sr-only">{routine.title}</span>
    </button>
  {:else}
    <div class="stepper" role="group" aria-label={m.routine_value_label({ title: routine.title })}>
      <button
        type="button"
        aria-label={m.routine_decrease({ title: routine.title, step: valueText(step, locale) })}
        disabled={todayValue <= 0}
        data-testid="routine-decrease"
        onclick={() => {
          setToday(todayValue - step);
        }}
      >
        <MinusIcon class="size-5" aria-hidden="true" />
      </button>
      <output class:done={doneToday} data-testid="routine-value" aria-live="polite">
        <strong>{valueText(todayValue, locale)}</strong>
        <span>/ {amountText(routine.targetValue, routine.unit, locale)}</span>
      </output>
      <button
        type="button"
        aria-label={m.routine_increase({ title: routine.title, step: valueText(step, locale) })}
        data-testid="routine-increase"
        onclick={() => {
          setToday(todayValue + step);
        }}
      >
        <PlusIcon class="size-5" aria-hidden="true" />
      </button>
    </div>
  {/if}

  {#if loop}
    <RoutineLoopActions title={routine.title} done={doneToday} {...loop} />
  {/if}

  <section aria-label={m.routine_recent()}>
    <h4 class="label">{m.routine_recent()}</h4>
    <ol class="recent">
      {#each recent as date (date)}
        {@const log = logs.get(date)}
        <li>
          <button
            type="button"
            class="day"
            class:has-note={Boolean(log?.note)}
            aria-label={dayLine(routine, date, log, locale)}
            data-testid="routine-day"
            data-date={date}
            onclick={(event: MouseEvent & { currentTarget: HTMLButtonElement }) => {
              onPickDay(routine, date, event.currentTarget);
            }}
          >
            <span>{Number(date.slice(8, 10))}</span>
            <span
              class="mark l{grassLevel(routine.kind, routine.targetValue, log?.value ?? 0)}"
              aria-hidden="true"
            ></span>
          </button>
        </li>
      {/each}
    </ol>
  </section>

  <RoutineConsistency {routine} {today} {madeOn} {locale} />

  <GrassHeatmap
    {routine}
    {today}
    {locale}
    onPick={(date: string, from: SVGElement) => {
      onPickDay(routine, date, from);
    }}
  />

  {#if routine.kind === 'metric'}
    <RoutineSparkline {routine} {today} {locale} />
  {/if}

  {#if routine.team}
    <p class="team" data-testid="routine-team">
      <UsersIcon class="size-3.5" aria-hidden="true" />
      {m.routine_team_summary({
        participants: routine.team.participants,
        today: routine.team.checkedInToday,
      })}
    </p>
  {/if}
</article>

<style>
  .card {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    min-width: 0;
    gap: 0.875rem;
    padding: 1rem;
    border: 1px solid var(--border);
    border-radius: 0.75rem;
    background: var(--card);
    color: var(--card-foreground);
  }

  header {
    display: flex;
    align-items: flex-start;
    gap: 0.75rem;
  }

  .icon {
    display: grid;
    flex: none;
    width: 2.5rem;
    height: 2.5rem;
    place-items: center;
    border-radius: 0.625rem;
    background: var(--hue-soft);
    font-size: 1.25rem;
  }

  .name {
    flex: 1;
    min-width: 0;
  }

  h3 {
    overflow: hidden;
    font-size: 1rem;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 0.75rem;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
  }

  .streak {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    color: var(--foreground);
    font-weight: 600;
  }

  .check,
  .stepper button {
    display: inline-flex;
    min-height: var(--spacing-touch);
    align-items: center;
    justify-content: center;
    gap: 0.5rem;
    border: 1px solid var(--border);
    border-radius: 0.625rem;
    font-weight: 500;
  }

  .check {
    width: 100%;
  }

  .check[aria-pressed='true'] {
    border-color: var(--hue);
    background: var(--hue-soft);
  }

  .check[aria-pressed='true'] :global(svg) {
    color: var(--hue);
  }

  .check:focus-visible,
  .stepper button:focus-visible,
  .day:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }

  .stepper {
    display: grid;
    grid-template-columns: var(--spacing-touch) minmax(0, 1fr) var(--spacing-touch);
    align-items: center;
    gap: 0.5rem;
  }

  .stepper button:disabled {
    opacity: 0.4;
  }

  output {
    display: flex;
    min-width: 0;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: center;
    gap: 0.375rem;
    color: var(--muted-foreground);
  }

  output strong {
    color: var(--foreground);
    font-size: 1.375rem;
    font-variant-numeric: tabular-nums;
  }

  output.done strong {
    color: var(--hue);
  }

  .label {
    margin-bottom: 0.375rem;
    color: var(--muted-foreground);
    font-size: 0.75rem;
    font-weight: 500;
  }

  .recent {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 3px;
  }

  .day {
    position: relative;
    display: grid;
    width: 100%;
    min-height: var(--spacing-touch);
    place-items: center;
    gap: 2px;
    padding-block: 3px;
    border: 1px solid var(--border);
    border-radius: 0.375rem;
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }

  .mark {
    width: 0.75rem;
    height: 0.75rem;
    border-radius: 3px;
  }

  .day.has-note::after {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 4px;
    height: 4px;
    border-radius: 50%;
    background: currentColor;
    content: '';
  }

  .l0 {
    background: var(--grass-empty);
  }

  .l1 {
    background: var(--grass-1);
  }

  .l2 {
    background: var(--grass-2);
  }

  .l3 {
    background: var(--grass-3);
  }

  .l4 {
    background: var(--grass-4);
  }

  .team {
    display: flex;
    align-items: center;
    gap: 0.375rem;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
  }

  @media (max-width: 26.25rem) {
    .card {
      padding: 0.75rem;
    }

    .recent {
      grid-template-columns: repeat(auto-fit, minmax(min(var(--spacing-touch), 100%), 1fr));
    }
  }
</style>
