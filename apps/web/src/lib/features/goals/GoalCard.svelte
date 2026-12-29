<!--
  A goal in the alignment tree: its light, its title and period, how it keeps
  pace with its days, and the weighted progress of its key results as a bar. A
  goal aligned under another is set in under it; one that asks for this week's
  check-in says so.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { GoalPace } from '$lib/logic/goal-forecast.ts';
  import { wholePercent } from '$lib/logic/goal-view.ts';
  import type { GoalView } from '$lib/state/goal-types.ts';

  import GoalPacePill from './GoalPacePill.svelte';
  import GoalStatusBadge from './GoalStatusBadge.svelte';

  interface Props {
    view: GoalView;
    /** None for a goal that is archived or dropped. */
    pace: GoalPace | undefined;
    depth: 0 | 1;
    selected: boolean;
    href: string;
    onSelect: () => void;
  }

  let { view, pace, depth, selected, href, onSelect }: Props = $props();

  const percent = $derived(wholePercent(view.progressPercent));
</script>

<a
  class="card"
  data-depth={depth}
  data-testid="goal-card"
  data-goal-id={view.goal.id}
  aria-current={selected ? 'true' : undefined}
  {href}
  onclick={(event: MouseEvent) => {
    if (event.defaultPrevented || event.button !== 0) return;
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    onSelect();
  }}
>
  <span class="head">
    <GoalStatusBadge status={view.goal.status} />
    <span class="title">{view.goal.title}</span>
  </span>
  <span class="meta">
    {#if view.goal.periodLabel}<span>{view.goal.periodLabel}</span>{/if}
    <span>{m.goals_progress({ percent })}</span>
    {#if pace}<GoalPacePill {pace} />{/if}
    {#if view.needsCheckin}
      <span class="due" data-testid="goal-needs-checkin">{m.goals_needs_checkin()}</span>
    {/if}
    {#if view.goal.archivedAt !== null}<span>{m.goals_archived()}</span>{/if}
  </span>
  <span class="bar" aria-hidden="true"><span class="fill" style:width="{percent}%"></span></span>
</a>

<style>
  .card {
    display: grid;
    gap: 0.375rem;
    min-height: 2.75rem;
    padding: 0.625rem 0.75rem;
    border-radius: var(--radius);
    border: 1px solid var(--border);
    background: var(--card);
    color: var(--card-foreground);
    text-decoration: none;
  }
  .card:hover {
    background: var(--accent);
  }
  .card:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .card[aria-current='true'] {
    border-color: var(--primary);
    box-shadow: inset 3px 0 0 var(--primary);
  }
  .card[data-depth='1'] {
    margin-left: 1.25rem;
    position: relative;
  }
  .card[data-depth='1']::before {
    content: '';
    position: absolute;
    left: -0.75rem;
    top: -0.375rem;
    bottom: 50%;
    width: 0.5rem;
    border-left: 1px solid var(--border);
    border-bottom: 1px solid var(--border);
    border-bottom-left-radius: 0.375rem;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-width: 0;
  }
  .title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 500;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem 0.75rem;
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .due {
    color: var(--foreground);
    font-weight: 500;
  }
  .bar {
    display: block;
    height: 0.375rem;
    border-radius: 999px;
    background: var(--muted);
    overflow: hidden;
  }
  .fill {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--primary);
  }
</style>
