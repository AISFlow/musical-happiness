<!--
  The team's challenge in a shared workspace: a routine chosen among those
  not archived, and the members who did it in the last 30 days, the most
  recently active first, each with their 30 days in a strip, the days of this
  week done and whether today is. Values alone: no member's note is read
  here. An answer for a routine chosen before the last is dropped.
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { addDays } from '$lib/logic/routine-days.ts';
  import { grassLevel } from '$lib/logic/routine-grass.ts';
  import type { RoutineParticipants, RoutineView } from '$lib/state/routine-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { dateText, dayState, daysThisWeekText } from './routine-text.ts';
  import type { RoutinesStore } from './routines.svelte.ts';

  interface Props {
    workspace: Workspace;
    store: RoutinesStore;
    routines: readonly RoutineView[];
    today: string;
    locale: string;
  }

  let { workspace, store, routines, today, locale }: Props = $props();

  const uid = $props.id();
  let chosen = $state<string | undefined>();
  let rows = $state.raw<RoutineParticipants | undefined>();
  let status = $state<'loading' | 'ready' | 'failed'>('loading');

  const routine = $derived(routines.find((one) => one.id === chosen) ?? routines[0]);
  const days = $derived(Array.from({ length: 30 }, (_, at) => addDays(today, at - 29)));
  /** A write of the reader's (including a backfill) reads the team rows again. */
  const asking = $derived(
    routine && {
      id: routine.id,
      at: `${routine.team?.participants}/${routine.team?.checkedInToday}/${store.writesDone}`,
    },
  );

  let asked = 0;
  $effect(() => {
    const question = asking;
    if (!question) return;
    const turn = (asked += 1);
    const stop = new AbortController();
    status = 'loading';
    store.participants(question.id, stop.signal).then(
      (answer) => {
        if (turn !== asked) return;
        rows = answer;
        status = 'ready';
        const ids = answer.participants.map((row) => row.userId);
        if (ids.length > 0) void workspace.learnUsers(ids, { members: true });
      },
      () => {
        if (turn === asked && !stop.signal.aborted) status = 'failed';
      },
    );
    return () => {
      asked += 1;
      stop.abort();
    };
  });
</script>

<section class="panel" aria-labelledby="{uid}-title" data-testid="routine-team-panel">
  <h2 id="{uid}-title">{m.routine_team_title()}</h2>
  {#if routine}
    <label class="pick">
      <span>{m.routine_team_pick()}</span>
      <select
        value={routine.id}
        onchange={(event) => {
          chosen = event.currentTarget.value;
        }}
        data-testid="routine-team-pick"
      >
        {#each routines as one (one.id)}
          <option value={one.id}>{one.icon ? `${one.icon} ` : ''}{one.title}</option>
        {/each}
      </select>
    </label>
    {#if routine.team}
      <p class="summary">
        {m.routine_team_summary({
          participants: routine.team.participants,
          today: routine.team.checkedInToday,
        })}
      </p>
    {/if}
    {#if status === 'failed'}
      <p class="muted" role="alert">{m.routine_team_failed()}</p>
    {:else if rows?.participants.length === 0}
      <p class="muted">{m.routine_team_empty()}</p>
    {:else if rows}
      <ul class="rows" data-hue={routine.color} aria-busy={status === 'loading'}>
        {#each rows.participants as row (row.userId)}
          {@const name = workspace.userName(row.userId) ?? m['centerPanel.unknown-user']()}
          {@const values = new Map(row.days.map((day) => [day.date, day.value]))}
          <li data-testid="routine-team-row">
            <div class="who">
              <span class="person">{name}</span>
              {#if row.checkedInToday}
                <span class="today" title={m.routine_team_today_done()}>
                  <CheckIcon class="size-3.5" aria-hidden="true" />
                  <span class="sr-only">{m.routine_team_today_done()}</span>
                </span>
              {/if}
              <span class="week">{daysThisWeekText(row.thisWeekDone)}</span>
            </div>
            <svg
              role="img"
              viewBox="0 0 {30 * 7} 8"
              preserveAspectRatio="none"
              aria-label={m.routine_team_row_label({ name })}
            >
              {#each days as date, at (date)}
                {@const value = values.get(date) ?? 0}
                <rect
                  class="l{grassLevel(routine.kind, routine.targetValue, value)}"
                  x={at * 7}
                  width="6"
                  height="8"
                  rx="1"
                >
                  <title>
                    {dateText(date, locale)}: {dayState(
                      routine,
                      value > 0 ? { value } : undefined,
                      locale,
                    )}
                  </title>
                </rect>
              {/each}
            </svg>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted" role="status">{m.app_loading()}</p>
    {/if}
  {/if}
</section>

<style>
  .panel {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-content: start;
    gap: 0.75rem;
    padding: 1rem;
    border: 1px solid var(--border);
    border-radius: 0.75rem;
    background: var(--card);
  }

  h2 {
    font-size: 1rem;
    font-weight: 600;
  }

  .pick {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.25rem;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
  }

  select {
    width: 100%;
    min-width: 0;
    min-height: var(--spacing-touch);
    padding-inline: 0.5rem;
    border: 1px solid var(--input);
    border-radius: 0.5rem;
    background: var(--background);
    color: var(--foreground);
    font-size: var(--text-base);
  }

  @media (pointer: fine) and (min-width: 48rem) {
    select {
      font-size: var(--text-sm);
    }
  }

  .summary,
  .muted {
    color: var(--muted-foreground);
    font-size: 0.8125rem;
  }

  .rows {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
  }

  .rows[aria-busy='true'] {
    opacity: 0.6;
  }

  li {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.25rem;
  }

  .who {
    display: flex;
    align-items: center;
    gap: 0.375rem;
    font-size: 0.875rem;
  }

  .person {
    overflow: hidden;
    min-width: 0;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .today {
    display: inline-flex;
    color: var(--hue);
  }

  .week {
    margin-inline-start: auto;
    color: var(--muted-foreground);
    font-size: 0.75rem;
    white-space: nowrap;
  }

  svg {
    display: block;
    width: 100%;
    height: 0.625rem;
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
</style>
