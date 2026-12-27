<!--
  The papers chosen to be compared, at the foot of the list while there are any: how many,
  the comparison itself (PaperCompareDialog.svelte, fetched when it is opened), and a way to
  let them go.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const compareChunk = new LazyChunk(() => import('./PaperCompareDialog.svelte'));
</script>

<script lang="ts">
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { LibraryStore } from '$lib/state/library.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { COMPARE_MAX, COMPARE_MIN, type PaperSelection } from './paper-selection.svelte.ts';

  interface Props {
    selection: PaperSelection;
    store: LibraryStore;
    /** Whether the reader may read the annotations of the papers: a guest may not. */
    withMarks: boolean;
    /** The papers were let go, and this with them: the focus has to go elsewhere. */
    onCleared: () => void;
  }

  let { selection, store, withMarks, onCleared }: Props = $props();

  let open = $state(false);
  const count = $derived(selection.papers.length);
</script>

{#if count > 0}
  <div
    class="library-compare-bar flex flex-wrap items-center gap-2 rounded-lg border bg-card p-2 shadow-sm"
    data-testid="library-compare-bar"
  >
    <Button
      type="button"
      size="sm"
      class="roomy:min-h-touch"
      disabled={count < COMPARE_MIN}
      data-testid="library-compare-open"
      onclick={() => {
        open = true;
      }}
    >
      {m.library_compare_open({ count: String(count) })}
    </Button>
    <Button
      type="button"
      variant="ghost"
      size="sm"
      class="roomy:min-h-touch"
      data-testid="library-compare-clear"
      onclick={() => {
        selection.clear();
        onCleared();
      }}
    >
      {m.library_compare_clear()}
    </Button>
    <span class="min-w-0 text-xs text-muted-foreground" role="status">
      {#if count < COMPARE_MIN}
        {m.library_compare_too_few({ min: String(COMPARE_MIN) })}
      {:else if selection.full}
        {m.library_compare_full({ max: String(COMPARE_MAX) })}
      {/if}
    </span>
  </div>
{/if}

<LazyDialog chunk={compareChunk} bind:open>
  {#snippet children(CompareDialog)}
    <CompareDialog bind:open papers={selection.papers} {store} {withMarks} />
  {/snippet}
</LazyDialog>
