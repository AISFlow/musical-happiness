<!--
  What the reader page does for the screen, for a test: the address changes the
  article open, and nothing else, so the screen keeps its store.
-->
<script lang="ts">
  import { untrack } from 'svelte';
  import ReaderScreen from '$lib/features/reader/ReaderScreen.svelte';
  import type { ReaderApi } from '$lib/state/reader-types.ts';

  interface Props {
    reader: () => Promise<ReaderApi>;
    itemId: string;
    /** Is given the way to open another article, as following its link does. */
    opens: (open: (id: string) => void) => void;
  }

  let { reader, itemId: first, opens }: Props = $props();

  let itemId = $state(untrack(() => first));
  untrack(() => {
    opens((id) => {
      itemId = id;
    });
  });
</script>

<ReaderScreen
  {reader}
  workspaceId="ws"
  {itemId}
  hrefOf={() => '/reader'}
  onOpen={() => undefined}
/>
