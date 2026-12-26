<!-- The papers of the library as they are listed: title, authors, year, and what became of the file. -->
<script lang="ts">
  import GlobeIcon from '@lucide/svelte/icons/globe';
  import LockIcon from '@lucide/svelte/icons/lock';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { IngestStatus, LibraryItemView } from '$lib/state/library-types.ts';
  import type { SelectedPaperRef } from '$lib/state/library.svelte.ts';

  import { paperKey } from './library-filter.ts';
  import { formatAuthors } from './snippet.ts';

  interface Props {
    papers: readonly LibraryItemView[];
    selected: SelectedPaperRef | undefined;
    onOpen: (paper: LibraryItemView, row: EventTarget | null) => void;
  }

  let { papers, selected, onOpen }: Props = $props();

  const selectedKey = $derived(selected?.kind === 'item' ? paperKey(selected) : undefined);

  function statusLabel(status: IngestStatus): string {
    switch (status) {
      case 'done':
        return m.library_status_done();
      case 'pending':
      case 'running':
        return m.library_status_indexing();
      case 'skipped':
        return m.library_status_skipped();
      case 'dead_letter':
        return m.library_status_failed();
      default:
        return '';
    }
  }
</script>

<ul class="flex flex-col gap-2" data-testid="library-items-list">
  {#each papers as item (paperKey(item))}
    {@const current = paperKey(item) === selectedKey}
    <li>
      <button
        type="button"
        data-testid="library-item-row"
        aria-current={current ? 'true' : undefined}
        class={[
          'flex w-full flex-col gap-1 rounded-lg border p-3 text-left transition-colors hover:bg-muted roomy:min-h-touch',
          current ? 'border-foreground bg-accent' : 'bg-card',
        ]}
        onclick={(event: MouseEvent) => {
          onOpen(item, event.currentTarget);
        }}
      >
        <div class="flex items-center justify-between gap-2">
          <span class="min-w-0 truncate text-sm font-medium text-foreground">
            {item.title || item.fileName || item.citekey || item.itemKey}
          </span>
          <span class="flex shrink-0 items-center gap-1 text-xs text-muted-foreground">
            {#if item.visibility === 'workspace'}
              <GlobeIcon class="size-3.5" aria-hidden="true" />
            {:else}
              <LockIcon class="size-3.5" aria-hidden="true" />
            {/if}
            {#if item.pageCount > 0}
              <span>{m.library_page_count({ count: String(item.pageCount) })}</span>
            {/if}
          </span>
        </div>
        <div class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
          {#if formatAuthors(item.authors)}
            <span class="truncate">{formatAuthors(item.authors)}</span>
          {/if}
          {#if item.year}<span>{item.year}</span>{/if}
          {#if statusLabel(item.ingestStatus)}
            <span>{statusLabel(item.ingestStatus)}</span>
          {/if}
          {#if item.backlinkCount > 0}
            <span>{m.library_cited_count({ count: String(item.backlinkCount) })}</span>
          {/if}
        </div>
      </button>
    </li>
  {/each}
</ul>
