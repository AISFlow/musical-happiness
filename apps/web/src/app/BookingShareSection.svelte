<!--
  The booking pages of office hours in a board's share dialog, which the shell draws
  beside its intake forms: `BookingPagesSection` is fetched as its own chunk the first
  time it is drawn, and a page's link is the whole address of its token.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const bookingPagesChunk = new LazyChunk(
    () => import('$lib/features/booking/BookingPagesSection.svelte'),
  );
</script>

<script lang="ts">
  import type { Container } from '$lib/logic/wire.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import LazyView from './LazyView.svelte';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    board: Container;
    router: Router;
  }

  let { workspace, board, router }: Props = $props();

  const bookUrl = (token: string): string =>
    new URL(router.href({ bookToken: token }), location.href).href;
</script>

<LazyView chunk={bookingPagesChunk} quiet>
  {#snippet children(BookingPagesSection)}
    <BookingPagesSection {workspace} {board} {bookUrl} />
  {/snippet}
</LazyView>
