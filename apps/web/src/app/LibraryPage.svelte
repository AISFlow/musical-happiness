<!--
  The workspace Paper RAG Library screen (`/w/{workspaceId}/library`), loaded
  lazily on demand so pre-auth, shell, board, wiki, and file-viewer chunks
  download zero bytes of library code.
-->
<script lang="ts">
  import LibraryScreen from '$lib/features/library/LibraryScreen.svelte';
  import type { LibraryApi, PaperBacklinkView } from '$lib/state/library-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import QuickImportLink from './QuickImportLink.svelte';
  import { ANY_VIEW } from './route-path.ts';
  import type { Router } from './router.svelte.ts';

  let {
    workspace,
    router,
    workspaceId,
    loadApi,
  }: {
    workspace: Workspace;
    router: Router;
    workspaceId: string;
    loadApi: () => Promise<LibraryApi>;
  } = $props();

  function openBacklink(backlink: PaperBacklinkView): void {
    if (backlink.targetKind === 'wiki_page') {
      router.go({
        kind: 'wiki',
        workspaceId: backlink.workspaceId,
        wikiId: backlink.containerId,
        pageId: backlink.blockId,
      });
      return;
    }
    router.go({
      kind: 'board',
      workspaceId: backlink.workspaceId,
      boardId: backlink.containerId,
      viewId: ANY_VIEW,
      cardId: backlink.blockId,
    });
  }
</script>

{#key workspaceId}
  <LibraryScreen {workspace} {workspaceId} {loadApi} onOpenBacklink={openBacklink}>
    {#snippet quickImport()}<QuickImportLink format="bibliography" />{/snippet}
  </LibraryScreen>
{/key}
