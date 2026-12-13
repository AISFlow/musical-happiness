<!--
  Button and lazy citations dialog for a wiki page (`listBlockCitations`,
  `createBlockCitation`, `deleteBlockCitation`), loaded on first click so
  plain wikis download zero library dialog code.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const citationsDialogChunk = new LazyChunk(
    () => import('$lib/features/library/CardCitationsDialog.svelte'),
  );
</script>

<script lang="ts">
  import QuoteIcon from '@lucide/svelte/icons/quote';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { WikiStore } from '$lib/state/wiki.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  interface Props {
    workspace: Workspace;
    wiki: WikiStore;
    pageId: string;
  }

  let { workspace, wiki, pageId }: Props = $props();

  const workspaceId = $derived(wiki.container?.workspaceId);
  const shown = $derived(
    Boolean(
      workspace.backend.library && workspace.me?.id && !wiki.container?.isTemplate && workspaceId,
    ),
  );
  const targetKey = $derived(`${wiki.wikiId}\u0000${pageId}`);
  const closedFor = (_key: string): boolean => false;
  let open = $derived(closedFor(targetKey));

  function writeJoined<T>(write: () => Promise<T>): Promise<T> {
    return wiki.writeJoined(write);
  }
</script>

{#if shown && workspaceId}
  <IconButton
    label={m.wiki_citations_open()}
    data-testid="wiki-citations-open"
    onclick={() => {
      citationsDialogChunk.ensure();
      open = true;
    }}
  >
    <QuoteIcon class="size-4" />
  </IconButton>

  <LazyDialog chunk={citationsDialogChunk} bind:open>
    {#snippet children(CardCitationsDialog)}
      <CardCitationsDialog
        bind:open
        {workspace}
        {workspaceId}
        containerId={wiki.wikiId}
        blockId={pageId}
        targetKind="wiki_page"
        canEdit={wiki.canEdit}
        {writeJoined}
      />
    {/snippet}
  </LazyDialog>
{/if}
