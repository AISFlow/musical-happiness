<!--
  The goals of the workspace in the address, loaded on demand: the screen is
  the feature's (GoalsWorkspace.svelte); the goal selected, and where a goal
  or the board of a key result opens, are the address's.
-->
<script lang="ts">
  import GoalsWorkspace from '$lib/features/goals/GoalsWorkspace.svelte';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { placeRoute, type Route } from './route-path.ts';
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

  function containerRoute(containerId: string): Route {
    const found = workspace.containers.find((one) => one.id === containerId);
    if (found) return placeRoute({ workspaceId, id: found.id, kind: found.kind });
    return { kind: 'board', workspaceId, boardId: containerId };
  }
</script>

{#key workspaceId}
  <GoalsWorkspace
    {workspace}
    {workspaceId}
    {goalId}
    goalHref={(id: string | undefined) => router.href(goalRoute(id))}
    containerHref={(id: string) => router.href(containerRoute(id))}
    onGoal={(id: string | undefined) => {
      router.go(goalRoute(id));
    }}
    onOpenContainer={(id: string) => {
      router.go(containerRoute(id));
    }}
  />
{/key}
