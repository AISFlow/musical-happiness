<!--
  Takes the entries the filters ask for out of the catalog, every page of them and in the
  order shown: copied as Markdown, or saved as a CSV file. Those not shown yet are read
  first (`readAll`); where one page cannot be read nothing is taken out, and it says so.
-->
<script lang="ts">
  import ClipboardCopyIcon from '@lucide/svelte/icons/clipboard-copy';
  import FileDownIcon from '@lucide/svelte/icons/file-down';
  import { onDestroy } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { csvBlob } from '$lib/logic/csv.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { CatalogEntry } from '$lib/state/catalog-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { catalogCsv, catalogMarkdown } from './catalog-export.ts';

  interface Props {
    /** What the entries are of: the catalog chosen, or all of them. */
    title: string;
    /** Every entry the filters ask for, in the order shown; none where they could not all be read. */
    readAll: () => Promise<readonly CatalogEntry[] | undefined>;
    catalogName: (entry: CatalogEntry) => string;
    /** The entries of other filters are on their way: those shown are not these. */
    disabled: boolean;
  }

  let { title, readAll, catalogName, disabled }: Props = $props();

  /** How long what was done is said, in milliseconds. */
  const SAID_FOR = 5000;

  let said = $state('');
  let working = $state(false);
  let quiet: ReturnType<typeof setTimeout> | undefined;

  function say(text: string): void {
    clearTimeout(quiet);
    said = text;
    quiet = setTimeout(() => {
      said = '';
    }, SAID_FOR);
  }

  onDestroy(() => {
    clearTimeout(quiet);
  });

  /** Does `take` with every entry, one press at a time, and says what became of it. */
  async function out(
    take: (entries: Promise<readonly CatalogEntry[]>) => Promise<string>,
  ): Promise<void> {
    if (working) return;
    working = true;
    clearTimeout(quiet);
    said = m.catalog_export_reading();
    const reading = readAll();
    const every = reading.then((all) => {
      if (!all) throw new Error('not every entry could be read');
      return all;
    });
    try {
      say(await take(every));
    } catch {
      // Read, and yet not taken out: the browser let nothing write the clipboard.
      say((await reading) ? m.catalog_export_refused() : m.catalog_export_failed());
    } finally {
      working = false;
    }
  }

  /** The clipboard is given the promise of the text within the press, as Safari wants it. */
  async function copy(entries: Promise<readonly CatalogEntry[]>): Promise<string> {
    const { clipboard } = navigator;
    const text = entries.then((all) => catalogMarkdown(title, all));
    if (typeof ClipboardItem === 'undefined' || typeof clipboard.write !== 'function') {
      await clipboard.writeText(await text);
    } else {
      const plain = text.then((markdown) => new Blob([markdown], { type: 'text/plain' }));
      await clipboard.write([new ClipboardItem({ 'text/plain': plain })]);
    }
    return m.catalog_export_copied({ count: (await entries).length });
  }

  async function save(entries: Promise<readonly CatalogEntry[]>): Promise<string> {
    const all = await entries;
    saveBlob(csvBlob(catalogCsv(all, catalogName)), fileName(title, '.csv', 'catalog'));
    return m.catalog_export_saved({ count: all.length });
  }
</script>

<div class="takeout" data-testid="catalog-export">
  <p class="said" role="status" data-testid="catalog-export-said">{said}</p>
  <Button
    variant="outline"
    size="sm"
    class="roomy:min-h-touch"
    aria-busy={working}
    {disabled}
    data-testid="catalog-copy-markdown"
    onclick={() => void out(copy)}
  >
    <ClipboardCopyIcon aria-hidden="true" />
    {m.catalog_export_markdown()}
  </Button>
  <Button
    variant="outline"
    size="sm"
    class="roomy:min-h-touch"
    aria-busy={working}
    {disabled}
    data-testid="catalog-export-csv"
    onclick={() => void out(save)}
  >
    <FileDownIcon aria-hidden="true" />
    {m.catalog_export_csv()}
  </Button>
</div>

<style>
  .takeout {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 0.5rem;
  }
  .said {
    flex: 1 1 12rem;
    margin: 0;
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }
  /* Nothing said takes no line of its own on a phone. */
  .said:empty {
    flex: 0 0 0;
  }
</style>
