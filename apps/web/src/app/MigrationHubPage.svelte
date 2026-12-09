<!--
  Route host for `/w/{workspaceId}/migrate` (`Wave 29W`), loaded on demand via `LazyChunk`
  so pre-auth, shell, board, and wiki bundles stay at `+0 B`.
-->
<script lang="ts">
  import MigrationHubScreen, {
    type FolderPackResult,
  } from '$lib/features/migration-hub/MigrationHubScreen.svelte';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { placeRoute, type Router } from './router.svelte.ts';

  let {
    workspace,
    router,
    workspaceId,
  }: { workspace: Workspace; router: Router; workspaceId: string } = $props();

  async function packFolder(files: FileList): Promise<FolderPackResult> {
    const { packFolderAsZip } = await import('$lib/features/shell/folder-zip.ts');
    return packFolderAsZip(files);
  }
</script>

{#key workspaceId}
  <MigrationHubScreen
    {workspace}
    {workspaceId}
    {packFolder}
    containerHref={(place: ContainerPlace) => router.href(placeRoute(place))}
    onOpenContainer={(place: ContainerPlace) => {
      router.openContainer(place);
    }}
  />
{/key}
