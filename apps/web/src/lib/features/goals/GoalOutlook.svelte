<!--
  Where the goal opened is headed: its pace, the rate its check-ins tell beside the one it
  takes to be done in time, and how far the boards are that its key results count cards of
  (linked-boards.svelte.ts). From all of it a check-in is drafted for the reader to go over;
  nothing is posted here.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import NotebookPenIcon from '@lucide/svelte/icons/notebook-pen';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import type { CalendarDate } from '$lib/logic/dates.ts';
  import { displayCalendarDate } from '$lib/logic/format.ts';
  import { forecastOf, type GoalPace, type ReaderDay } from '$lib/logic/goal-forecast.ts';
  import { boardResults, draftOf, rollupOf } from '$lib/logic/goal-rollup.ts';
  import { wholePercent } from '$lib/logic/goal-view.ts';
  import type { GoalDetail } from '$lib/state/goal-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { draftWords, elapsedText, pointsText } from './goal-pace-words.ts';
  import GoalPacePill from './GoalPacePill.svelte';
  import { LinkedBoards } from './linked-boards.svelte.ts';

  interface Props {
    workspace: Workspace;
    detail: GoalDetail;
    pace: GoalPace;
    day: ReaderDay;
    /** Puts a draft in the check-in's composer; `false` where it has no room for it. */
    onDraft: (draft: string) => boolean;
  }

  let { workspace, detail, pace, day, onDraft }: Props = $props();

  const uid = $props.id();
  const locale = getLocale();
  let full = $state(false);

  const forecast = $derived(forecastOf(pace, detail.history, day));
  const dateText = (date: CalendarDate): string =>
    displayCalendarDate(date, { locale, timeZone: day.timeZone });
  const outcome = $derived.by(() => {
    const { velocity, finish } = forecast;
    if (velocity === undefined) return m.goal_rate_unknown();
    if (finish === undefined) return m.goal_forecast_never();
    const date = dateText(finish);
    if (!pace.deadline) return m.goal_forecast_done({ date });
    return finish > pace.deadline.due
      ? m.goal_forecast_late({ date })
      : m.goal_forecast_in_time({ date });
  });
  const weekly = (points: number, signed = false): string =>
    m.goal_rate_weekly({ points: pointsText(points, locale, signed) });
  /** With less than a week left a rate a week says little: it is what is left, and by when. */
  const needed = $derived.by(() => {
    const { required, left } = forecast;
    if (!pace.deadline || required === undefined) return undefined;
    const { due, daysLeft } = pace.deadline;
    if (daysLeft >= 7) return weekly(required);
    return m.goal_rate_by_due({ points: pointsText(left, locale), date: dateText(due) });
  });

  // Neither the workspace nor the reader changes under the page (`GoalsPage` keys it).
  const linked = untrack(() => new LinkedBoards(workspace));
  /** New with each reading of the goal: cards come, go and fall due without moving a value. */
  const boardIds = $derived([
    ...new Set(
      boardResults(detail.view.keyResults, workspace.containers).map((kr) => kr.sourceContainerId),
    ),
  ]);
  function count(ids: readonly string[], on: ReaderDay): void {
    void linked.read(ids, on);
  }
  $effect(() => {
    const [ids, on] = [boardIds, day];
    untrack(() => {
      count(ids, on);
    });
    return () => {
      linked.stop();
    };
  });
  /** None once a count failed: the one before it is no longer known to hold. */
  const rollup = $derived(
    linked.status !== 'failed' && linked.boards.length > 0 ? rollupOf(linked.boards) : undefined,
  );

  function draft(): void {
    const known = { pace, boards: linked.settled };
    full = !onDraft(draftOf(detail.view, known, draftWords(locale)));
  }
</script>

<section class="outlook" aria-labelledby="{uid}-pace" data-testid="goal-outlook">
  <div class="line">
    <h3 id="{uid}-pace">{m.goal_pace_label()}</h3>
    <GoalPacePill {pace} />
  </div>
  {#if pace.elapsed !== undefined}
    <div class="track" aria-hidden="true">
      <span class="fill" style:width="{wholePercent(pace.progress)}%"></span>
      <span class="now" style:left="{pace.elapsed}%"></span>
    </div>
    <p>{elapsedText(pace.progress, pace.elapsed)}</p>
  {:else if pace.state !== 'completed'}
    <p>{m.goal_pace_set_dates()}</p>
  {/if}
  {#if pace.state !== 'completed'}
    <dl data-testid="goal-forecast">
      {#if forecast.velocity !== undefined}
        <div>
          <dt>{m.goal_rate_recent()}</dt>
          <dd>{weekly(forecast.velocity, true)}</dd>
        </div>
      {/if}
      {#if needed}
        <div>
          <dt>{m.goal_rate_needed()}</dt>
          <dd>{needed}</dd>
        </div>
      {/if}
      <div>
        <dt>{m.goal_forecast_label()}</dt>
        <dd>{outcome}</dd>
      </div>
    </dl>
  {/if}

  {#if rollup !== undefined || linked.partial || linked.status !== 'ready'}
    <div class="linked" aria-busy={linked.status === 'reading'} data-testid="goal-linked">
      <h4>{m.goal_linked_title()}</h4>
      {#if linked.status === 'failed'}
        <p role="alert">{m.goal_linked_failed()}</p>
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          onclick={() => {
            count(boardIds, day);
          }}
        >
          {m.app_retry()}
        </Button>
      {:else if linked.status === 'reading' && !rollup}
        <p role="status">{m.goal_linked_reading()}</p>
      {:else}
        {#if rollup?.percent !== undefined}
          <p class="figures">
            <span>
              {m.goal_linked_done({
                done: rollup.done,
                total: rollup.total,
                percent: rollup.percent,
              })}
            </span>
            {#if rollup.overdue > 0}
              <span class="late">{m.goal_linked_overdue({ count: rollup.overdue })}</span>
            {/if}
          </p>
        {:else if rollup}
          <p>{m.goal_linked_empty()}</p>
        {/if}
        {#each linked.boards.filter(({ ruled }) => !ruled) as board (board.id)}
          <p>{m.goal_linked_no_rule({ title: board.title })}</p>
        {/each}
        {#if linked.partial}
          <p>{m.goal_linked_partial()}</p>
        {:else if linked.boards.some(({ open }) => !open)}
          <p>{m.goal_linked_private()}</p>
        {/if}
      {/if}
    </div>
  {/if}

  <div>
    <Button
      variant="outline"
      size="sm"
      class="roomy:min-h-touch"
      aria-describedby={full ? `${uid}-full` : undefined}
      data-testid="goal-draft"
      onclick={draft}
    >
      <NotebookPenIcon aria-hidden="true" />
      {m.goal_draft()}
    </Button>
    {#if full}<p id="{uid}-full" role="alert">{m.goal_draft_full()}</p>{/if}
  </div>
</section>

<style>
  .outlook,
  .linked {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
    gap: 0.5rem;
  }
  .outlook {
    padding: 0.75rem;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--card);
  }
  .line,
  .figures {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem 0.75rem;
  }
  .line,
  p,
  dt {
    color: var(--muted-foreground);
    font-size: 0.8125rem;
  }
  h3,
  h4,
  p,
  dl,
  dd {
    margin: 0;
  }
  p {
    overflow-wrap: anywhere;
  }
  h3 {
    color: var(--foreground);
    font-size: 1rem;
    font-weight: 500;
  }
  h4,
  dd,
  .figures {
    color: var(--foreground);
    font-size: 0.875rem;
  }
  h4 {
    font-weight: 500;
  }
  .track {
    position: relative;
    width: 100%;
    height: 0.5rem;
    border-radius: 999px;
    background: var(--muted);
  }
  .fill {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--primary);
  }
  /* Where the progress would be by now, if it went by the days. */
  .now {
    position: absolute;
    inset-block: -0.25rem;
    width: 2px;
    background: var(--foreground);
    transform: translateX(-50%);
  }
  dl {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem 1.5rem;
    font-variant-numeric: tabular-nums;
  }
  .late {
    color: var(--destructive);
  }
  .linked {
    width: 100%;
    padding-top: 0.5rem;
    border-top: 1px solid var(--border);
  }
</style>
