<!--
  What of the deck is shown (all, due, hard and leeches, new, and the words searched
  for), how many cards that leaves, and those cards as Markdown: copied, or saved as a
  `.md` file.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import SearchIcon from '@lucide/svelte/icons/search';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { DECK_FILTERS, type DeckFilter } from '$lib/logic/fsrs-deck-filter.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { FsrsCardView } from '$lib/state/fsrs-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { shownCardsMarkdown } from './deck-export.ts';
  import { deckFilterLabel } from './fsrs-labels.ts';

  interface Props {
    filter: DeckFilter;
    search: string;
    /** The cards the filter and the search leave. */
    shown: readonly FsrsCardView[];
    /** How many cards were read, and how many there are to read (those due, or all). */
    loaded: number;
    total: number;
    ready: boolean;
    /** Today where the reader is, `YYYY-MM-DD`. */
    today: () => string;
  }

  let {
    filter = $bindable(),
    search = $bindable(),
    shown,
    loaded,
    total,
    ready,
    today,
  }: Props = $props();

  let notice = $state('');

  const markdown = (): string => shownCardsMarkdown({ cards: shown, filter, search, day: today() });

  function download(): void {
    const name = fileName(`${m.fsrs_deck_title()} ${today()}`, '.md', 'flashcards');
    saveBlob(new Blob([markdown()], { type: 'text/markdown;charset=utf-8' }), name);
    notice = m.fsrs_tsv_exported({ name });
  }
</script>

<div class="flex flex-col gap-2" data-testid="fsrs-deck-toolbar">
  <div class="flex flex-wrap items-center gap-2">
    <div
      class="flex flex-wrap items-center gap-1.5"
      role="group"
      aria-label={m.fsrs_filter_label()}
    >
      {#each DECK_FILTERS as mode (mode)}
        <button
          type="button"
          aria-pressed={filter === mode}
          data-testid="fsrs-filter-{mode}"
          class={[
            'min-h-8 min-w-11 rounded-full border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
            filter === mode
              ? 'border-foreground bg-foreground text-background'
              : 'border-border bg-background text-muted-foreground hover:bg-muted',
          ]}
          onclick={() => {
            filter = mode;
            notice = '';
          }}
        >
          {deckFilterLabel(mode)}
        </button>
      {/each}
    </div>
    <div class="fsrs-search relative min-w-0 flex-1">
      <SearchIcon
        class="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground"
        aria-hidden="true"
      />
      <input
        type="search"
        bind:value={search}
        placeholder={m.fsrs_search_placeholder()}
        aria-label={m.fsrs_search_placeholder()}
        data-testid="fsrs-search-input"
        class="min-h-9 w-full rounded-md border border-input-border bg-background pr-3 pl-8 text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
      />
    </div>
  </div>

  <div class="flex flex-wrap items-center justify-between gap-2">
    <p class="text-xs text-muted-foreground tabular-nums" role="status">
      {#if ready}
        <span data-testid="fsrs-shown-count">
          {m.fsrs_shown_count({ shown: shown.length, total })}
        </span>
        {#if loaded < total}
          <span data-testid="fsrs-shown-cut">{m.fsrs_shown_cut({ loaded })}</span>
        {/if}
      {/if}
    </p>
    <div class="flex flex-wrap items-center gap-2" role="group" aria-label={m.fsrs_export_label()}>
      <CopyButton
        size="sm"
        text={markdown()}
        label={m.fsrs_export_copy()}
        disabled={!ready || shown.length === 0}
        testId="fsrs-export-copy"
        onCopied={() => {
          notice = '';
        }}
        onFailed={() => {
          notice = m.fsrs_export_copy_failed();
        }}
      />
      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={!ready || shown.length === 0}
        class="gap-1.5 roomy:min-h-touch"
        data-testid="fsrs-export-download"
        onclick={download}
      >
        <DownloadIcon class="size-3.5" aria-hidden="true" />
        {m.fsrs_export_download()}
      </Button>
    </div>
  </div>
  <!-- In the page from the start: a live region made with its words is often not read. -->
  <p
    class="text-xs text-muted-foreground empty:hidden"
    role="status"
    data-testid="fsrs-export-notice"
  >
    {notice}
  </p>
</div>

<style>
  .fsrs-search {
    flex-basis: 12rem;
    max-width: 24rem;
  }
</style>
