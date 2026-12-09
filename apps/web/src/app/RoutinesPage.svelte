<!--
  The routines of the workspace in the address, loaded on demand: the screen
  is the feature's (features/routines/RoutinesScreen.svelte), anew for each
  workspace.
-->
<script lang="ts">
  import RoutinesScreen from '$lib/features/routines/RoutinesScreen.svelte';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace, workspaceId }: { workspace: Workspace; workspaceId: string } = $props();
</script>

{#key workspaceId}
  <RoutinesScreen {workspace} {workspaceId} />
{/key}
