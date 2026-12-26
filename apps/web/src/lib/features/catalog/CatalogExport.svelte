<!--
  Takes the entries the filters ask for out of the catalog, every page of them and in the
  order chosen: copied as Markdown, or saved as a CSV file. Those not shown yet are read
  first (`readAll`); where not all of them can be, nothing is taken out, and it says why.
-->
<script lang="ts">
  import ClipboardCopyIcon from '@lucide/svelte/icons/clipboard-copy';
  import FileDownIcon from '@lucide/svelte/icons/file-down';
  import { onDestroy } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { CatalogEntry } from '$lib/state/catalog-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { EveryEntry } from './catalog-hub.svelte.ts';
  import { catalogCsv, catalogMarkdown } from './catalog-export.ts';
  import { READ_MOST } from './catalog.ts';

  interface Props {
    /** What the entries are of: the catalog chosen, or all of them. */
    title: string;
    /** Every entry the filters ask for, in the order chosen as it is called, or why not. */
    readAll: () => Promise<EveryEntry>;
    catalogName: (entry: CatalogEntry) => string;
    /** The entries of other filters are on their way: those shown are not these. */
    disabled: boolean;
  }

  let { title, readAll, catalogName, disabled }: Props = $props();

  /** How long what was done is said, in milliseconds. */
  const SAID_FOR = 5000;

  let said = $state('');
  let working = $state(false);
  let gone = false;
  let quiet: ReturnType<typeof setTimeout> | undefined;

  onDestroy(() => {
    gone = true;
    clearTimeout(quiet);
  });

  /** Does `take`, one press at a time, and says what became of it. */
  async function out(take: () => Promise<string>): Promise<void> {
    if (working) return;
    working = true;
    clearTimeout(quiet);
    said = m.catalog_export_reading();
    const outcome = await take();
    working = false;
    if (gone) return;
    said = outcome;
    quiet = setTimeout(() => {
      said = '';
    }, SAID_FOR);
  }

  function whyNot(why: Extract<EveryEntry, string>): string {
    switch (why) {
      case 'failed':
        return m.catalog_export_failed();
      case 'many':
        return m.catalog_export_many({
          count: new Intl.NumberFormat(getLocale()).format(READ_MOST),
        });
      case 'left':
        return m.catalog_export_left();
    }
  }

  /** The clipboard is given the promise of the text within the press, as Safari wants it. */
  async function write(clipboard: Clipboard, text: Promise<string>): Promise<void> {
    if (typeof ClipboardItem === 'undefined' || typeof clipboard.write !== 'function') {
      await clipboard.writeText(await text);
      return;
    }
    const plain = text.then((markdown) => new Blob([markdown], { type: 'text/plain' }));
    const put = async () => {
      await clipboard.write([new ClipboardItem({ 'text/plain': plain })]);
    };
    // Refused at once, the text is on its way still, and may fail with no one waiting for it.
    await Promise.all([put(), plain]);
  }

  async function copy(): Promise<string> {
    // Not there on a page that is not secure: nothing is read for it.
    const clipboard = navigator.clipboard as Clipboard | undefined;
    if (!clipboard) return m.catalog_export_refused();
    const name = title;
    const reading = readAll();
    const text = reading.then((all) => {
      if (typeof all === 'string') throw new Error(`not every entry was read: ${all}`);
      return catalogMarkdown(name, all);
    });
    // Both are waited for: a clipboard that refuses at once leaves the text on its way.
    const [written] = await Promise.allSettled([write(clipboard, text), text]);
    const all = await reading;
    if (typeof all === 'string') return whyNot(all);
    return written.status === 'fulfilled'
      ? m.catalog_export_copied({ count: all.length })
      : m.catalog_export_refused();
  }

  async function save(): Promise<string> {
    const name = title;
    const all = await readAll();
    if (typeof all === 'string') return whyNot(all);
    // The screen was left while they were read: no file comes after that.
    if (gone) return '';
    try {
      saveBlob(catalogCsv(all, catalogName), fileName(name, '.csv', 'catalog'));
    } catch {
      return m.catalog_export_unsaved();
    }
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
