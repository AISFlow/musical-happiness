<!--
  The reader's work in the workspace of the address, loaded on demand: the
  screen is the feature's (features/my-work/MyWorkScreen.svelte), anew for each
  workspace and each reader; where a card opens is the address's.
-->
<script lang="ts">
  import MyWorkScreen from '$lib/features/my-work/MyWorkScreen.svelte';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { goToPlace, routeOfPlace, type Place } from './places.ts';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
    workspaceId: string;
  }

  let { workspace, router, workspaceId }: Props = $props();

  const placeOf = (boardId: string, cardId: string): Place => ({
    kind: 'card',
    id: cardId,
    containerId: boardId,
    workspaceId,
  });
</script>

{#key `${workspaceId} ${workspace.me?.id ?? ''}`}
  <MyWorkScreen
    {workspace}
    {workspaceId}
    hrefOf={(boardId: string, cardId: string) =>
      router.href(routeOfPlace(router, placeOf(boardId, cardId)))}
    onOpenCard={(boardId: string, cardId: string) => {
      goToPlace(router, placeOf(boardId, cardId));
    }}
  />
{/key}
