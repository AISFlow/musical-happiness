<!--
  The local graph of the page shown, where the wiki's outline column has it
  (`OutlineColumns`): the feature's panel (LocalGraphPanel.svelte), fetched
  when first shown, so that the app's first load carries none of it. A node
  opens where the full graph's would (graph-route.ts); with Cmd or Ctrl, a page
  of this wiki beside the page shown (`splitOpener`).
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const panelChunk = new LazyChunk(() => import('$lib/features/graph/LocalGraphPanel.svelte'));
</script>

<script lang="ts">
  import type { GraphNode } from '$lib/state/graph-types.ts';
  import { splitOpener } from '$lib/state/split-pane.svelte.ts';
  import type { WikiStore } from '$lib/state/wiki.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { routeOf } from './graph-route.ts';
  import LazyView from './LazyView.svelte';
  import type { Router } from './router.svelte.ts';

  let {
    workspace,
    router,
    wiki,
    pageId,
  }: { workspace: Workspace; router: Router; wiki: WikiStore; pageId: string } = $props();

  const workspaceId = $derived(wiki.container?.workspaceId);
</script>

<LazyView chunk={panelChunk}>
  {#snippet children(LocalGraphPanel)}
    {#if workspaceId}
      {@const id = workspaceId}
      {#key pageId}
        <LocalGraphPanel
          {workspace}
          workspaceId={id}
          focusId={pageId}
          hrefOf={(node: GraphNode) => router.href(routeOf(id, node))}
          onOpen={(node: GraphNode, beside: boolean) => {
            if (beside) return Boolean(splitOpener(workspace).open?.(node.id));
            router.go(routeOf(id, node));
            return true;
          }}
          fullHref={router.href({ kind: 'graph', workspaceId: id })}
        />
      {/key}
    {/if}
  {/snippet}
</LazyView>
