<!--
  The goal on the page: its light, title, period and days, the goal it is
  aligned under and those under it, its progress with the sparkline of its
  check-ins, where it is headed (`outlook`), and its key results. What is done
  to it is the caller's.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { wholePercent } from '$lib/logic/goal-view.ts';
  import type { GoalDetail, GoalView, KeyResultView } from '$lib/state/goal-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import GoalSparkline from './GoalSparkline.svelte';
  import GoalStatusBadge from './GoalStatusBadge.svelte';
  import KeyResultRow from './KeyResultRow.svelte';

  interface Props {
    detail: GoalDetail;
    /** The workspace's goals, by which the parent and the children are named. */
    goals: readonly GoalView[];
    /** Whether the caller may remove the goal (owner, maker, or workspace admin). */
    canDelete: boolean;
    /** Where the goal is headed (`GoalOutlook`), for one under way. */
    outlook?: Snippet | undefined;
    goalHref: (goalId: string) => string;
    containerHref: (containerId: string) => string;
    onGoal: (goalId: string) => void;
    onOpenContainer: (containerId: string) => void;
    onEdit: () => void;
    onArchive: (archived: boolean) => void;
    onDelete: () => void;
    onAddKeyResult: () => void;
    onValue: (kr: KeyResultView, value: number) => void;
    onRemoveKeyResult: (kr: KeyResultView) => void;
  }

  let {
    detail,
    goals,
    canDelete,
    outlook,
    goalHref,
    containerHref,
    onGoal,
    onOpenContainer,
    onEdit,
    onArchive,
    onDelete,
    onAddKeyResult,
    onValue,
    onRemoveKeyResult,
  }: Props = $props();

  const uid = $props.id();

  const goal = $derived(detail.view.goal);
  const titleOf = (goalId: string): string =>
    goals.find((view) => view.goal.id === goalId)?.goal.title ?? '…';
  const days = $derived(
    [goal.startDate, goal.dueDate].some(Boolean)
      ? `${goal.startDate ?? ''} – ${goal.dueDate ?? ''}`
      : '',
  );
</script>

{#snippet goalLink(goalId: string)}
  <a
    href={goalHref(goalId)}
    onclick={(event: MouseEvent) => {
      if (event.defaultPrevented || event.button !== 0) return;
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      onGoal(goalId);
    }}
  >
    {titleOf(goalId)}
  </a>
{/snippet}

<article class="detail" data-testid="goal-detail" aria-labelledby="{uid}-title">
  <header>
    <div class="line">
      <GoalStatusBadge status={goal.status} />
      {#if goal.periodLabel}<span class="muted">{goal.periodLabel}</span>{/if}
      {#if days}<span class="muted">{days}</span>{/if}
    </div>
    <h2 id="{uid}-title">{goal.title}</h2>
    {#if goal.description}<p class="description">{goal.description}</p>{/if}
    <div class="actions">
      <Button variant="outline" size="sm" class="roomy:min-h-touch" onclick={onEdit}>
        {m.goals_edit()}
      </Button>
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        onclick={() => {
          onArchive(goal.archivedAt === null);
        }}
      >
        {goal.archivedAt === null ? m.goals_archive() : m.goals_unarchive()}
      </Button>
      {#if canDelete}
        <Button
          variant="ghost"
          size="sm"
          class="ml-auto text-muted-foreground hover:text-destructive roomy:min-h-touch"
          onclick={onDelete}
        >
          {m.goals_delete()}
        </Button>
      {/if}
    </div>
  </header>

  <section class="progress" aria-label={m.goals_progress_heading()}>
    <p class="percent" data-testid="goal-detail-percent">
      {m.goals_progress({ percent: wholePercent(detail.view.progressPercent) })}
    </p>
    <GoalSparkline history={detail.history} />
  </section>

  {@render outlook?.()}

  {#if goal.parentGoalId || detail.childGoalIds.length > 0}
    <section class="alignment">
      {#if goal.parentGoalId}
        <p><span class="muted">{m.goals_parent()}</span> {@render goalLink(goal.parentGoalId)}</p>
      {/if}
      {#if detail.childGoalIds.length > 0}
        <p class="muted">{m.goals_children()}</p>
        <ul>
          {#each detail.childGoalIds as childId (childId)}
            <li>{@render goalLink(childId)}</li>
          {/each}
        </ul>
      {/if}
    </section>
  {/if}

  <section class="krs">
    <div class="line">
      <h3>{m.goals_kr_title()}</h3>
      <Button
        variant="outline"
        size="sm"
        class="ml-auto roomy:min-h-touch"
        disabled={detail.view.keyResults.length >= 20}
        onclick={onAddKeyResult}
        data-testid="key-result-add"
      >
        {m.goals_kr_add()}
      </Button>
    </div>
    {#if detail.view.keyResults.length === 0}
      <p class="muted">{m.goals_kr_empty()}</p>
    {:else}
      <ul class="list">
        {#each detail.view.keyResults as kr (kr.id)}
          <KeyResultRow
            {kr}
            {containerHref}
            {onOpenContainer}
            onValue={(value: number) => {
              onValue(kr, value);
            }}
            onRemove={() => {
              onRemoveKeyResult(kr);
            }}
          />
        {/each}
      </ul>
    {/if}
  </section>
</article>

<style>
  .detail {
    display: grid;
    gap: 1.25rem;
    min-width: 0;
  }
  header {
    display: grid;
    gap: 0.5rem;
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.375rem 0.75rem;
  }
  h2 {
    margin: 0;
    font-size: 1.375rem;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  h3 {
    margin: 0;
    font-size: 1rem;
    font-weight: 500;
  }
  .description {
    margin: 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .muted {
    font-size: 0.875rem;
    color: var(--muted-foreground);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
  .progress {
    display: grid;
    gap: 0.25rem;
  }
  .percent {
    margin: 0;
    font-size: 1.125rem;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .alignment p {
    margin: 0;
  }
  .alignment ul {
    margin: 0.25rem 0 0;
    padding-left: 1.25rem;
  }
  .alignment a {
    display: inline-flex;
    align-items: center;
    min-height: 2.75rem;
    color: var(--primary);
    text-decoration: underline;
  }
  .krs {
    display: grid;
    gap: 0.5rem;
    padding-top: 1rem;
    border-top: 1px solid var(--border);
  }
  .list {
    margin: 0;
    padding: 0;
    list-style: none;
  }
</style>
