<!--
  What of the library is listed: with a PDF, cited, with notes, of one year, and in what
  order; how many papers that leaves; and those papers as one `.bib` file.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';

  import DownloadIcon from '@lucide/svelte/icons/download';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { bibtexFile } from '$lib/logic/citation-export.ts';
  import { triggerBlobDownload } from '$lib/state/library.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { isFiltering, NO_FILTER, PAPER_SORTS, type PaperSort } from './library-filter.ts';
  import type { LibraryPapers } from './library-papers.svelte.ts';

  interface Props {
    papers: LibraryPapers;
    /** Whether the reader may read notes and highlights, which a guest may not. */
    withNotes: boolean;
  }

  let { papers, withNotes }: Props = $props();

  const FILE_NAME = 'fvoci-library.bib';
  const SORT_NAMES: Readonly<Record<PaperSort, () => string>> = {
    updated: m.library_sort_updated,
    added: m.library_sort_added,
    year: m.library_sort_year,
    title: m.library_sort_title,
    author: m.library_sort_author,
  };

  const chips = $derived([
    { id: 'pdf' as const, label: m.library_filter_pdf() },
    { id: 'cited' as const, label: m.library_filter_cited() },
    ...(withNotes ? [{ id: 'notes' as const, label: m.library_filter_notes() }] : []),
  ]);
  /** The years to choose from, with the one chosen though no paper listed now is of it. */
  const years = $derived.by(() => {
    const { year } = papers.filter;
    return year === undefined || papers.years.includes(year)
      ? papers.years
      : [year, ...papers.years];
  });
  /** An export waits for the rest of the library, which it is of too. */
  let exporting = $state(false);
  const reading = $derived(exporting || papers.restAfter !== undefined || papers.needsNotes);
  const left = new AbortController();
  onDestroy(() => {
    left.abort();
  });

  /** What was last exported, said until something else is chosen. */
  let exported = $state('');

  async function exportListed(): Promise<void> {
    exporting = true;
    const all = await papers.allForExport(left.signal);
    exporting = false;
    if (!all) {
      if (papers.allExportFailed) exported = m.library_action_failed();
      return;
    }
    if (papers.listed.length === 0) return;
    const text = bibtexFile(papers.listed, all);
    if (text === undefined) {
      exported = m.library_action_failed();
      return;
    }
    const file = new Blob([text], { type: 'application/x-bibtex;charset=utf-8' });
    triggerBlobDownload(file, FILE_NAME);
    exported = m.library_export_filtered_done({ count: papers.listed.length, name: FILE_NAME });
  }

  function chooseYear(value: string): void {
    papers.choose({ year: value === '' ? undefined : Number(value) });
    exported = '';
  }
</script>

{#snippet chip(id: string, label: string, pressed: boolean, onclick: () => void)}
  <button
    type="button"
    aria-pressed={pressed}
    data-testid="library-filter-{id}"
    class={[
      'min-h-8 min-w-11 rounded-full border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
      pressed
        ? 'border-foreground bg-foreground text-background'
        : 'border-border bg-background text-muted-foreground hover:bg-muted',
    ]}
    onclick={() => {
      onclick();
      exported = '';
    }}
  >
    {label}
  </button>
{/snippet}

<div class="flex flex-col gap-2" data-testid="library-filter-bar">
  <div
    class="flex flex-wrap items-center gap-1.5"
    role="group"
    aria-label={m.library_filter_label()}
  >
    {@render chip('all', m.library_scope_all(), !isFiltering(papers.filter), () => {
      papers.choose(NO_FILTER);
    })}
    {#each chips as { id, label } (id)}
      {@render chip(id, label, papers.filter[id], () => {
        papers.choose({ [id]: !papers.filter[id] });
      })}
    {/each}
  </div>

  <div class="flex flex-wrap items-center gap-2">
    {#if papers.yearsDiffer || papers.filter.year !== undefined}
      <select
        aria-label={m.library_filter_year()}
        value={papers.filter.year === undefined ? '' : String(papers.filter.year)}
        data-testid="library-filter-year"
        class="library-choice min-h-9 min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
        onfocus={() => {
          // Papers not read yet may be of other years.
          papers.goOn();
        }}
        onchange={(event) => {
          chooseYear(event.currentTarget.value);
        }}
      >
        <option value="">{m.library_filter_year_any()}</option>
        {#each years as year (year)}
          <option value={String(year)}>{year}</option>
        {/each}
      </select>
    {/if}
    <select
      aria-label={m.library_sort_label()}
      value={papers.sort}
      data-testid="library-sort"
      class="library-choice min-h-9 min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
      onchange={(event) => {
        const chosen = PAPER_SORTS.find((sort) => sort === event.currentTarget.value);
        if (chosen) papers.order(chosen);
        exported = '';
      }}
    >
      {#each PAPER_SORTS as sort (sort)}
        <option value={sort}>{SORT_NAMES[sort]()}</option>
      {/each}
    </select>
  </div>

  <div class="flex flex-wrap items-center justify-between gap-2">
    <p
      class="text-xs text-muted-foreground tabular-nums"
      role="status"
      data-testid="library-shown-count"
    >
      {#if papers.needsNotes}
        {m.library_filter_reading_notes()}
      {:else}
        {m.library_shown_count({ shown: papers.count, total: papers.total })}
        {#if reading}{m.library_filter_reading()}{/if}
        {#if papers.cutAt !== undefined}
          {m.library_filter_partial({ loaded: papers.cutAt, total: papers.total })}
        {/if}
        {#if papers.notesCut}{m.library_filter_notes_partial()}{/if}
        {#if papers.cut}{m.library_export_cut()}{/if}
      {/if}
    </p>
    {#if papers.failed}
      <Button
        type="button"
        variant="outline"
        size="sm"
        data-testid="library-filter-retry"
        onclick={() => {
          papers.retry();
        }}
      >
        {m.app_retry()}
      </Button>
    {/if}
    <Button
      type="button"
      variant="outline"
      size="sm"
      disabled={reading || papers.cut || papers.listed.length === 0}
      class="gap-1.5 roomy:min-h-touch"
      data-testid="library-export-filtered"
      onclick={() => void exportListed()}
    >
      <DownloadIcon class="size-3.5" aria-hidden="true" />
      {m.library_export_filtered()}
    </Button>
  </div>
  <!-- In the page from the start: a live region made with its words is often not read. -->
  <p
    class="text-xs text-muted-foreground empty:hidden"
    role="status"
    data-testid="library-export-notice"
  >
    {exported}
  </p>
</div>

<style>
  .library-choice {
    flex: 1 1 8rem;
  }
</style>
