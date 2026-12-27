<!--
  The reader of the workspace in the address, loaded on demand: the screen is the
  feature's (ReaderScreen.svelte); which item is open is the address's (`?item=`).
-->
<script lang="ts">
  import ReaderScreen from '$lib/features/reader/ReaderScreen.svelte';
  import type { ReaderApi } from '$lib/state/reader-types.ts';

  import type { Router } from './router.svelte.ts';

  let {
    router,
    reader,
    workspaceId,
    synced,
  }: {
    router: Router;
    reader: () => Promise<ReaderApi>;
    workspaceId: string;
    synced?: number | undefined;
  } = $props();

  const itemId = $derived(router.route.kind === 'reader' ? router.route.readerItemId : undefined);
</script>

{#key workspaceId}
  <ReaderScreen
    {reader}
    {workspaceId}
    {itemId}
    {synced}
    hrefOf={(readerItemId: string | undefined) =>
      router.href({ kind: 'reader', workspaceId, readerItemId })}
    onOpen={(readerItemId: string | undefined) => {
      router.go({ kind: 'reader', workspaceId, readerItemId });
    }}
  />
{/key}
