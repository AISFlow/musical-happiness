<!--
  The taste and place catalogs of the workspace in the address, loaded on
  demand: the screen is the feature's (CatalogHub.svelte). Another workspace is
  another screen, with nothing of the last one's readings.
-->
<script lang="ts">
  import CatalogHub from '$lib/features/catalog/CatalogHub.svelte';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace, workspaceId }: { workspace: Workspace; workspaceId: string } = $props();
</script>

{#key workspaceId}
  <CatalogHub {workspace} {workspaceId} />
{/key}
