<!--
  Papers side by side (logic/paper-compare.ts): the columns shown are the reader's choice,
  the papers its rows or its columns, and what is shown is what is saved, as a Markdown table
  or as CSV. What the reader marked in the papers is read when the comparison is opened.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import { untrack } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { canonicalDoi, doiAddress } from '$lib/logic/citation-export.ts';
  import { citekeyOf } from '$lib/logic/citation-export-key.ts';
  import { csvBlob, csvText } from '$lib/logic/csv.ts';
  import {
    COMPARE_COLUMNS,
    compareTable,
    MARK_COLUMNS,
    summarized,
    type CompareColumn,
    type CompareWords,
    type ComparedPaper,
  } from '$lib/logic/paper-compare.ts';
  import { markdownTable } from '$lib/logic/table-export.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { LibraryItemView } from '$lib/state/library-types.ts';
  import type { LibraryStore } from '$lib/state/library.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { ComparedMarks } from './compared-marks.svelte.ts';
  import PaperCompareMatrix from './PaperCompareMatrix.svelte';
  import { formatAuthors } from './snippet.ts';

  interface Props {
    open: boolean;
    papers: readonly LibraryItemView[];
    store: LibraryStore;
    withMarks: boolean;
  }

  let { open = $bindable(), papers, store, withMarks }: Props = $props();

  const page = (label: string): string => m.library_annotation_page({ page: label });
  const WORDS: CompareWords = {
    citation: m.library_compare_citekey(),
    columns: {
      title: m.library_compare_paper_title(),
      authors: m.library_compare_authors(),
      year: m.library_filter_year(),
      venue: m.library_compare_venue(),
      marked: m.library_compare_marked(),
      highlights: m.library_compare_highlights(),
      excerpts: m.library_compare_excerpts(),
      notes: m.library_compare_notes(),
      doi: m.library_compare_doi(),
    },
    page,
    markedTo: (last, total) =>
      total > 0
        ? m.library_compare_marked_of({ page: String(last), total: String(total) })
        : m.library_compare_marked_to({ page: String(last) }),
    unmarked: m.library_compare_unmarked(),
    unmarkedYet: m.library_compare_unmarked_yet(),
    reading: m.app_loading(),
    failed: m.library_compare_not_read(),
  };

  const marks = new ComparedMarks();
  const hidden = new SvelteSet<CompareColumn>();
  let turned = $state(false);
  let said = $state('');

  const offered = $derived(
    COMPARE_COLUMNS.filter((column) => withMarks || !MARK_COLUMNS.has(column)),
  );
  const columns = $derived(offered.filter((column) => !hidden.has(column)));
  const compared = $derived(
    papers.map((paper): ComparedPaper => ({
      citation: citekeyOf(paper),
      title: paper.title || paper.fileName || m.library_untitled(),
      authors: formatAuthors(paper.authors),
      year: paper.year ?? undefined,
      venue: paper.venue ?? '',
      doi: doiAddress(canonicalDoi(paper.doi)),
      pages: paper.pageCount,
      marks: marks.of(paper),
    })),
  );
  const rows = $derived(compareTable(compared, columns, WORDS, turned));
  const count = (state: 'reading' | 'failed'): number =>
    withMarks ? compared.filter((paper) => paper.marks === state).length : 0;
  const reading = $derived(count('reading'));
  const failed = $derived(count('failed'));

  let reader: AbortController | undefined;
  function readMarks(): void {
    reader?.abort();
    reader = new AbortController();
    void marks.read(papers, store, (list, more) => summarized(list, more, page), reader.signal);
  }
  // Each time it is opened: the papers are chosen while it is closed.
  $effect(() => {
    if (!open || !withMarks) return;
    untrack(() => {
      said = '';
      marks.forget();
      readMarks();
    });
    return () => reader?.abort();
  });

  function toggle(column: CompareColumn): void {
    if (!hidden.delete(column)) hidden.add(column);
  }

  function save(kind: 'md' | 'csv'): void {
    const name = fileName(m.library_compare_title(), `.${kind}`, 'papers');
    const blob =
      kind === 'csv'
        ? csvBlob(csvText(rows))
        : new Blob([markdownTable(rows)], { type: 'text/markdown' });
    saveBlob(blob, name);
    said = m.library_compare_saved({ name });
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    class="flex min-w-0 flex-col gap-3"
    style="max-width: min(calc(100% - 2rem), 110rem)"
    data-testid="library-compare-dialog"
  >
    <Dialog.Header>
      <Dialog.Title>{m.library_compare_title()}</Dialog.Title>
      <Dialog.Description>
        {m.library_compare_description({ count: String(papers.length) })}
      </Dialog.Description>
    </Dialog.Header>

    <div class="flex min-w-0 flex-wrap items-center gap-2">
      <Button
        type="button"
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        aria-pressed={turned}
        data-testid="library-compare-turn"
        onclick={() => {
          turned = !turned;
        }}
      >
        {turned ? m.library_compare_as_rows() : m.library_compare_as_columns()}
      </Button>
      {#each [['md', m.library_compare_markdown()], ['csv', m.library_compare_csv()]] as const as [kind, label] (kind)}
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          disabled={reading > 0}
          data-testid="library-compare-{kind}"
          onclick={() => {
            save(kind);
          }}
        >
          <DownloadIcon aria-hidden="true" />
          {label}
        </Button>
      {/each}
      <p class="min-w-0 text-xs text-muted-foreground" role="status">
        {reading > 0
          ? m.library_compare_reading({
              done: String(papers.length - reading),
              total: String(papers.length),
            })
          : said}
      </p>
    </div>

    <details class="min-w-0 text-sm">
      <summary class="cursor-pointer roomy:min-h-touch" data-testid="library-compare-columns">
        {m.library_compare_columns({
          shown: String(columns.length),
          total: String(offered.length),
        })}
      </summary>
      <div class="flex flex-wrap gap-2">
        {#each offered as column (column)}
          <label class="flex cursor-pointer items-center gap-1.5 roomy:min-h-touch">
            <input
              type="checkbox"
              class="size-4 accent-primary"
              checked={!hidden.has(column)}
              data-testid="library-compare-column-{column}"
              onchange={() => {
                toggle(column);
              }}
            />
            {WORDS.columns[column]}
          </label>
        {/each}
      </div>
    </details>

    {#if failed > 0}
      <div class="flex flex-wrap items-center gap-3">
        <p class="text-xs text-destructive" role="alert" data-testid="library-compare-failed">
          {m.library_compare_failed({ count: String(failed) })}
        </p>
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          data-testid="library-compare-retry"
          onclick={readMarks}
        >
          {m.app_retry()}
        </Button>
      </div>
    {/if}

    <PaperCompareMatrix {rows} />
  </Dialog.Content>
</Dialog.Root>
