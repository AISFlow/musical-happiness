<!--
  The taste and place catalogs of the workspace in the address, loaded on
  demand: the screen is the feature's (CatalogHub.svelte). Another workspace is
  another screen, with nothing of the last one's readings. The shell only clips
  what is too long for it, so the page scrolls here, at the edge of the pane.
-->
<script lang="ts">
  import CatalogHub from '$lib/features/catalog/CatalogHub.svelte';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace, workspaceId }: { workspace: Workspace; workspaceId: string } = $props();
</script>

{#key workspaceId}
  <div class="pane">
    <CatalogHub {workspace} {workspaceId} />
  </div>
{/key}

<style>
  .pane {
    height: 100%;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding-bottom: calc(var(--safe-bottom) + var(--keyboard));
  }
</style>
