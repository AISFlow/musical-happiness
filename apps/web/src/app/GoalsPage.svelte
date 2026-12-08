<!--
  The goals of the workspace in the address, loaded on demand: the screen is
  the feature's (GoalsWorkspace.svelte); the goal selected, and where a goal
  or the board of a key result opens, are the address's.
-->
<script lang="ts">
  import GoalsWorkspace from '$lib/features/goals/GoalsWorkspace.svelte';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { Router } from './router.svelte.ts';

  let {
    workspace,
    router,
    workspaceId,
    goalId,
  }: { workspace: Workspace; router: Router; workspaceId: string; goalId: string | undefined } =
    $props();

  const goalRoute = (id: string | undefined) =>
    ({ kind: 'goals', workspaceId, ...(id ? { goalId: id } : {}) }) as const;
</script>

{#key workspaceId}
  <GoalsWorkspace
    {workspace}
    {workspaceId}
    {goalId}
    goalHref={(id: string | undefined) => router.href(goalRoute(id))}
    boardHref={(boardId: string) => router.href({ kind: 'board', workspaceId, boardId })}
    onGoal={(id: string | undefined) => {
      router.go(goalRoute(id));
    }}
  />
{/key}
