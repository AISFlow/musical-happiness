<!--
  The head of a tree of pages (`PageTree`): what the tree is of, the buttons
  that make a page, and, in a wiki with more than a few, the box its pages are
  looked through with.
-->
<script lang="ts">
  import FileUpIcon from '@lucide/svelte/icons/file-up';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import type { Snippet } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';

  import FilterField from './FilterField.svelte';
  import type { TreeLabels } from './tree-actions.ts';

  interface Props {
    /** Of the heading, which names the tree. */
    id: string;
    labels: TreeLabels;
    /** How many pages there are, and how many of them were found. */
    pages: number;
    found: number;
    query: string;
    canEdit: boolean;
    busy: boolean;
    /** In the place of the buttons for a wiki. */
    actions: Snippet | undefined;
    onNew: () => void;
    onImport: (() => void) | undefined;
    /** On from the box to the first page found. */
    onEnter: () => void;
  }

  let {
    id,
    labels,
    pages,
    found,
    query = $bindable(),
    canEdit,
    busy,
    actions,
    onNew,
    onImport,
    onEnter,
  }: Props = $props();

  /** From how many pages on there is a box: fewer are seen at once. */
  const FILTERED_FROM = 5;
</script>

<div class="flex shrink-0 items-center gap-1 px-3 pt-3 pb-1">
  <h2 {id} class="min-w-0 flex-1 truncate text-xs font-medium text-muted-foreground">
    {labels.heading()}
  </h2>
  {#if canEdit}
    {#if actions}
      {@render actions()}
    {:else}
      {#if onImport}
        <IconButton
          label={m.wiki_import_document()}
          data-testid="import-document-page"
          disabled={busy}
          class="text-muted-foreground"
          onclick={onImport}
        >
          <FileUpIcon />
        </IconButton>
      {/if}
      <IconButton
        label={m.wiki_new_page()}
        data-testid="new-page"
        disabled={busy}
        class="text-muted-foreground"
        onclick={onNew}
      >
        <PlusIcon />
      </IconButton>
    {/if}
  {/if}
</div>
{#if labels.filter && (pages >= FILTERED_FROM || query !== '')}
  <div class="shrink-0 px-3 pb-2">
    <FilterField
      bind:value={query}
      label={labels.filter()}
      count={m.wiki_pages_found({ count: found })}
      testId="pages-filter"
      {onEnter}
    />
  </div>
{/if}
