<!--
  A quiet word on Today: how many goals of the reader's ask for this week's
  check-in (`dueGoalCheckins`), grouped by workspace when more than one space
  has due goals so every space is directly reachable. The goals' own code is
  not fetched until opened.
-->
<script lang="ts">
  import TargetIcon from '@lucide/svelte/icons/target';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { TodayGoalCheckin, TodayWorkspaceMeta } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    due: readonly TodayGoalCheckin[];
    /** Whether the server listed only the first of them. */
    more: boolean;
    /** Names the space of a check-in as the switcher names it. */
    spaceOf: (item: { workspace: TodayWorkspaceMeta }) => string;
    onOpen: (workspaceId: string) => void;
  }

  interface WorkspaceGroup {
    readonly workspaceId: string;
    readonly name: string;
    readonly count: number;
  }

  let { due, more, spaceOf, onOpen }: Props = $props();

  const groups = $derived.by((): readonly WorkspaceGroup[] => {
    const out: { workspaceId: string; name: string; count: number }[] = [];
    for (const item of due) {
      const workspaceId = item.workspace.workspaceId;
      const existing = out.find((group) => group.workspaceId === workspaceId);
      if (existing) existing.count += 1;
      else out.push({ workspaceId, name: spaceOf(item), count: 1 });
    }
    return out;
  });

  function countLabel(count: number, hasMore: boolean): string {
    return count === 1 && !hasMore
      ? m.today_goal_checkins_one()
      : m.today_goal_checkins({ count: hasMore ? `${count}+` : count });
  }
</script>

{#if groups.length === 1 && groups[0]}
  {@const only = groups[0]}
  <div class="flex min-w-0 flex-wrap items-center gap-2" data-print-hide>
    <Button
      variant="outline"
      size="sm"
      class="max-w-full min-w-0 gap-1.5 roomy:min-h-touch"
      data-testid="today-goal-checkins"
      data-workspace-id={only.workspaceId}
      onclick={() => {
        onOpen(only.workspaceId);
      }}
    >
      <TargetIcon class="size-3.5 shrink-0" aria-hidden="true" />
      <span class="truncate">{countLabel(only.count, more)}</span>
    </Button>
  </div>
{:else if groups.length > 1}
  <div class="flex min-w-0 flex-wrap items-center gap-2" data-print-hide>
    {#each groups as group (group.workspaceId)}
      {@const label = `${group.name} · ${countLabel(group.count, false)}`}
      <Button
        variant="outline"
        size="sm"
        class="max-w-full min-w-0 gap-1.5 roomy:min-h-touch"
        title={label}
        data-testid="today-goal-checkins"
        data-workspace-id={group.workspaceId}
        onclick={() => {
          onOpen(group.workspaceId);
        }}
      >
        <TargetIcon class="size-3.5 shrink-0" aria-hidden="true" />
        <span class="truncate">{label}</span>
      </Button>
    {/each}
  </div>
{/if}
