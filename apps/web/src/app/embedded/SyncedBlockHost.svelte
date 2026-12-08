<!--
  What draws and manages bi-directional synced blocks inside the workspace's
  bodies (`embeddedSyncedBlocks(workspace).drawing`, `synced-block.ts`,
  `synced-block-read.ts`). Set while the workspace's pane is shown.

  Each place lazily mounts `SyncedBlockView.svelte` on first use so the
  pre-auth boot bundle grows by 0 B.
-->
<script lang="ts">
  import { getAllContexts, mount, unmount } from 'svelte';

  import type { DocNode } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    embeddedSyncedBlocks,
    type SyncedBlockDrawing,
  } from '$lib/state/embedded-synced-blocks.svelte.ts';
  import { syncedBlocksStore } from '$lib/state/synced-blocks.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { Router } from '../router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
  }

  let { workspace, router }: Props = $props();

  const context = getAllContexts();

  function drawFailure(place: HTMLElement): void {
    const said = place.ownerDocument.createElement('p');
    said.className = 'my-1 rounded-lg border px-4 py-3 text-sm text-muted-foreground';
    said.setAttribute('role', 'alert');
    said.textContent = m.app_problem_load();
    place.replaceChildren(said);
  }

  function drawingOf(shown: Workspace): SyncedBlockDrawing {
    const store = syncedBlocksStore(shown);
    return {
      get workspaceId() {
        return shown.info?.id;
      },
      mount: (place, syncedBlockId, _containerId, blockId, detachContext) => {
        let stopped = false;
        let drawn: Record<string, unknown> | undefined;
        // Two-argument `.then` so mount errors propagate rather than masquerading as chunk failures.
        void import('./SyncedBlockView.svelte').then(
          ({ default: SyncedBlockView }) => {
            if (stopped) return;
            place.replaceChildren();
            drawn = mount(SyncedBlockView, {
              target: place,
              props: {
                workspace: shown,
                router,
                syncedBlockId,
                hostBlockId: blockId,
                detachContext,
              },
              context,
            });
          },
          () => {
            if (!stopped) drawFailure(place);
          },
        );
        return () => {
          if (stopped) return;
          stopped = true;
          if (drawn) void unmount(drawn);
          else place.replaceChildren();
        };
      },
      createSyncedBlock: async (containerId: string, blockId: string, initialBody?: DocNode) => {
        const created = await store.create(containerId, blockId, initialBody);
        return created?.id;
      },
      attachUsage: (syncedBlockId: string, containerId: string, blockId: string) =>
        store.attachUsage(syncedBlockId, containerId, blockId),
      detachUsage: (syncedBlockId: string, blockId: string) =>
        store.detachUsage(syncedBlockId, blockId),
    };
  }

  $effect.pre(() => {
    const held = embeddedSyncedBlocks(workspace);
    const drawing = drawingOf(workspace);
    held.drawing = drawing;
    return () => {
      if (held.drawing === drawing) held.drawing = undefined;
    };
  });
</script>
