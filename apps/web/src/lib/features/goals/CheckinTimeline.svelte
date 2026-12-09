<!--
  The check-ins of a goal, newest first: when and by whom, the light and the
  progress it kept, and its three lines. Older ones come a page at a time.
-->
<script lang="ts">
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import type { GoalCheckin } from '$lib/state/goal-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import GoalStatusBadge from './GoalStatusBadge.svelte';

  interface Props {
    checkins: readonly GoalCheckin[];
    hasMore: boolean;
    authorName: (userId: string) => string;
    /** Whether the reader may remove `checkin`: theirs, or as an administrator. */
    canRemove: (checkin: GoalCheckin) => boolean;
    onRemove: (checkin: GoalCheckin) => void;
    onMore: () => void;
  }

  let { checkins, hasMore, authorName, canRemove, onRemove, onMore }: Props = $props();

  const when = $derived(
    new Intl.DateTimeFormat(getLocale(), { dateStyle: 'medium', timeStyle: 'short' }),
  );
</script>

{#if checkins.length === 0}
  <p class="empty">{m.goals_timeline_empty()}</p>
{:else}
  <ol class="timeline" data-testid="checkin-timeline">
    {#each checkins as checkin (checkin.id)}
      <li class="entry" data-testid="checkin-entry">
        <div class="head">
          <GoalStatusBadge status={checkin.status} />
          <span class="by">
            {m.goals_checkin_by({
              name: authorName(checkin.authorId),
              date: when.format(checkin.createdAt),
            })}
          </span>
          <span class="percent">{m.goals_progress({ percent: checkin.progressPercent })}</span>
          {#if canRemove(checkin)}
            <button
              type="button"
              class="remove"
              aria-label={m.goals_checkin_delete()}
              onclick={() => {
                onRemove(checkin);
              }}
            >
              <Trash2Icon class="size-4" aria-hidden="true" />
            </button>
          {/if}
        </div>
        <dl>
          {#if checkin.progressNote}
            <dt>{m.goals_checkin_progress()}</dt>
            <dd>{checkin.progressNote}</dd>
          {/if}
          {#if checkin.blockersNote}
            <dt>{m.goals_checkin_blockers()}</dt>
            <dd>{checkin.blockersNote}</dd>
          {/if}
          {#if checkin.nextFocusNote}
            <dt>{m.goals_checkin_next()}</dt>
            <dd>{checkin.nextFocusNote}</dd>
          {/if}
        </dl>
      </li>
    {/each}
  </ol>
  {#if hasMore}
    <Button variant="outline" class="roomy:min-h-touch" onclick={onMore}>
      {m.goals_timeline_more()}
    </Button>
  {/if}
{/if}

<style>
  .empty {
    margin: 0;
    font-size: 0.875rem;
    color: var(--muted-foreground);
  }
  .timeline {
    display: grid;
    gap: 0.75rem;
    margin: 0;
    padding: 0 0 0 0.75rem;
    list-style: none;
    border-left: 2px solid var(--border);
  }
  .entry {
    display: grid;
    gap: 0.375rem;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem 0.5rem;
  }
  .by {
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .percent {
    margin-left: auto;
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }
  .remove {
    display: inline-grid;
    place-items: center;
    width: 2.75rem;
    height: 2.75rem;
    margin: -0.5rem -0.5rem -0.5rem 0;
    border-radius: var(--radius);
    color: var(--muted-foreground);
  }
  .remove:hover {
    background: var(--accent);
    color: var(--foreground);
  }
  dl {
    display: grid;
    gap: 0.125rem;
    margin: 0;
    font-size: 0.875rem;
  }
  dt {
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  dd {
    margin: 0 0 0.25rem;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
