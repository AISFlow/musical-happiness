<!--
  Lazy chunk boundary for `SearchDialogBody.svelte` so the workspace shell
  downloads the search combobox, hit renderer, and keyboard navigation only
  when the reader opens search.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const searchDialogBodyChunk = new LazyChunk(() => import('./SearchDialogBody.svelte'));
</script>

<script lang="ts">
  import type { Snippet } from 'svelte';

  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import type { SearchHit } from '$lib/state/content-search.ts';

  import type { SearchSession } from './search-session.svelte.ts';

  interface Props {
    open: boolean;
    session: SearchSession;
    containerOf: (hit: SearchHit) => string;
    hrefOf: (hit: SearchHit) => string;
    onGo: (hit: SearchHit) => void;
    returnTo: () => HTMLElement | undefined;
    withEntries?: boolean;
    locale: string;
    jumps?: Snippet<[string]> | undefined;
  }

  let {
    open = $bindable(),
    session,
    containerOf,
    hrefOf,
    onGo,
    returnTo,
    withEntries = false,
    locale,
    jumps,
  }: Props = $props();

  let inner = $state<{ focusField: () => void; leaving: () => void }>();

  export function leaving(): void {
    inner?.leaving();
  }

  export function focusField(): void {
    inner?.focusField();
  }
</script>

<LazyDialog chunk={searchDialogBodyChunk} bind:open backEntry={false}>
  {#snippet children(SearchDialogBody)}
    <SearchDialogBody
      bind:open
      bind:this={inner}
      {session}
      {containerOf}
      {hrefOf}
      {onGo}
      {returnTo}
      {withEntries}
      {locale}
      {jumps}
    />
  {/snippet}
</LazyDialog>
