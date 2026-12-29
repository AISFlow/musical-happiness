<!--
  What of the deck is shown (all, due, hard and leeches, new, those of one tag, and the
  words searched for), how many cards that leaves, and those cards to take away: as
  Markdown, copied or saved as a `.md` file, or as a sheet to print, with the answers or as
  a quiz without them.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import PrinterIcon from '@lucide/svelte/icons/printer';
  import SearchIcon from '@lucide/svelte/icons/search';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { DECK_FILTERS, type DeckFilter, type TagCount } from '$lib/logic/fsrs-deck-filter.ts';
  import type { SheetMode } from '$lib/logic/fsrs-study-sheet.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { FsrsCardView } from '$lib/state/fsrs-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import {
    sheetTitle,
    shownCardsMarkdown,
    shownCardsSheet,
    type ShownCards,
  } from './deck-export.ts';
  import { deckFilterLabel } from './fsrs-labels.ts';

  interface Props {
    filter: DeckFilter;
    search: string;
    /** The tag picked, if one is. */
    tag: string | undefined;
    /** The tags to pick from. */
    tags: readonly TagCount[];
    /** The cards the filter, the tag and the search leave. */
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
    tag = $bindable(),
    tags,
    shown,
    loaded,
    total,
    ready,
    today,
  }: Props = $props();

  const SHEETS = ['study', 'quiz'] as const;

  let notice = $state('');

  const taken = (): ShownCards => ({ cards: shown, filter, search, tag, day: today() });
  const markdown = (): string => shownCardsMarkdown(taken());

  function save(text: string, type: string, name: string): void {
    saveBlob(new Blob([text], { type: `${type};charset=utf-8` }), name);
    notice = m.fsrs_tsv_exported({ name });
  }

  function saveMarkdown(): void {
    const name = fileName(`${m.fsrs_deck_title()} ${today()}`, '.md', 'flashcards');
    save(markdown(), 'text/markdown', name);
  }

  function saveSheet(mode: SheetMode): void {
    const name = fileName(`${sheetTitle(mode)} ${today()}`, '.html', 'study-sheet');
    save(shownCardsSheet(taken(), mode), 'text/html', name);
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

  {#if tags.length > 0}
    <div
      class="flex flex-wrap items-center gap-1.5"
      role="group"
      aria-label={m.fsrs_tag_filter()}
      data-testid="fsrs-tag-filter"
    >
      {#each tags as each (each.tag)}
        <button
          type="button"
          aria-pressed={tag === each.tag}
          data-testid="fsrs-tag-chip"
          data-tag={each.tag}
          class={[
            'tag min-h-8 rounded-full border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
            tag === each.tag
              ? 'border-foreground bg-foreground text-background'
              : 'border-border bg-background text-muted-foreground hover:bg-muted',
          ]}
          onclick={() => {
            tag = tag === each.tag ? undefined : each.tag;
            notice = '';
          }}
        >
          <span class="truncate">#{each.tag}</span>
          <span class="tabular-nums">{each.count}</span>
        </button>
      {/each}
    </div>
  {/if}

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
        onclick={saveMarkdown}
      >
        <DownloadIcon class="size-3.5" aria-hidden="true" />
        {m.fsrs_export_download()}
      </Button>
      {#each SHEETS as mode (mode)}
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={!ready || shown.length === 0}
          class="gap-1.5 roomy:min-h-touch"
          data-testid="fsrs-export-sheet-{mode}"
          onclick={() => {
            saveSheet(mode);
          }}
        >
          <PrinterIcon class="size-3.5" aria-hidden="true" />
          {mode === 'study' ? m.fsrs_sheet_study() : m.fsrs_sheet_quiz()}
        </Button>
      {/each}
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

  .tag {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    max-width: 14rem;
  }
</style>
