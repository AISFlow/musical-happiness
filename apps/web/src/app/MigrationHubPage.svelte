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
    const [{ packFolderAsZip }, maxBytes] = await Promise.all([
      import('$lib/features/shell/folder-zip.ts'),
      // dropped: fall back to DEFAULT_MAX_IMPORT_BYTES when client-config cannot be read; server enforces the exact cap
      workspace.backend.maxImportBytes?.().catch(() => undefined),
    ]);
    return packFolderAsZip(files, 'keep', maxBytes);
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
