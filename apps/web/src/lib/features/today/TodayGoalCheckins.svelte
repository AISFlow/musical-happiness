<!--
  A quiet word on Today: how many goals of the reader's ask for this week's
  check-in (`dueGoalCheckins`), which opens the goals of the space of the
  first. The goals' own code is not fetched until then.
-->
<script lang="ts">
  import TargetIcon from '@lucide/svelte/icons/target';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { TodayGoalCheckin } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    due: readonly TodayGoalCheckin[];
    /** Whether the server listed only the first of them. */
    more: boolean;
    onOpen: (workspaceId: string) => void;
  }

  let { due, more, onOpen }: Props = $props();

  const label = $derived(
    due.length === 1 && !more
      ? m.today_goal_checkins_one()
      : m.today_goal_checkins({ count: more ? `${due.length}+` : due.length }),
  );
</script>

{#if due[0]}
  {@const first = due[0]}
  <div class="flex flex-wrap items-center gap-3" data-print-hide>
    <Button
      variant="outline"
      size="sm"
      class="shrink-0 gap-1.5 roomy:min-h-touch"
      data-testid="today-goal-checkins"
      onclick={() => {
        onOpen(first.workspace.workspaceId);
      }}
    >
      <TargetIcon class="size-3.5" aria-hidden="true" />
      {label}
    </Button>
  </div>
{/if}
