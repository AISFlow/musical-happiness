<!--
  The reader's imports: the feeds of an OPML file, or the bookmarks of a
  browser's or Pocket's, Raindrop's or Instapaper's export, each from a file
  chosen here and kept without anything fetched. What the last import did is
  said under them, with what it skipped. Then the pages of the bookmarks listed
  that have none yet, five at a time: nothing is fetched until asked here.
-->
<script lang="ts">
  import ImportWarnings from '$lib/components/import-warnings/ImportWarnings.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ReaderImported } from '$lib/state/reader-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { ReaderStore } from './reader-store.svelte.ts';

  let { store }: { store: ReaderStore } = $props();

  const uid = $props.id();
  let working = $state(false);
  let result = $state.raw<ReaderImported | undefined>(undefined);

  const pending = $derived(store.withoutPages);

  async function chose(kind: 'opml' | 'bookmarks', input: HTMLInputElement): Promise<void> {
    const file = input.files?.[0];
    input.value = '';
    if (!file || working) return;
    working = true;
    result = undefined;
    try {
      result = await store.importFile(kind, file);
    } finally {
      working = false;
    }
  }
</script>

<div class="import" data-testid="reader-import">
  <div class="pick">
    <label class="pick-label" for="{uid}-opml">{m.reader_import_opml_label()}</label>
    <p class="pick-hint" id="{uid}-opml-hint">{m.reader_import_opml_hint()}</p>
    <input
      id="{uid}-opml"
      type="file"
      accept=".opml,.xml,text/x-opml,text/xml,application/xml"
      aria-describedby="{uid}-opml-hint"
      disabled={working}
      onchange={(event) => void chose('opml', event.currentTarget)}
      data-testid="reader-import-opml"
    />
  </div>
  <div class="pick">
    <label class="pick-label" for="{uid}-bookmarks">{m.reader_import_bookmarks_label()}</label>
    <p class="pick-hint" id="{uid}-bookmarks-hint">{m.reader_import_bookmarks_hint()}</p>
    <input
      id="{uid}-bookmarks"
      type="file"
      accept=".html,.htm,.csv,text/html,text/csv"
      aria-describedby="{uid}-bookmarks-hint"
      disabled={working}
      onchange={(event) => void chose('bookmarks', event.currentTarget)}
      data-testid="reader-import-bookmarks"
    />
  </div>

  <div class="outcome" role="status" aria-live="polite">
    {#if working}
      {m.reader_import_working()}
    {:else if result}
      <span data-testid="reader-import-result">
        {m.reader_import_result({
          added: result.added,
          existing: result.existing,
          skipped: result.skipped + result.overLimit,
        })}
      </span>
    {/if}
  </div>
  {#if result && !working}
    <ImportWarnings
      warnings={result.warnings}
      leftOut={result.warningsLeftOut}
      testId="reader-import-warnings"
    />
  {/if}

  {#if pending.length > 0}
    <Button
      variant="outline"
      class="roomy:min-h-touch"
      disabled={store.busy || working}
      onclick={() => void store.snapshot(pending)}
      data-testid="reader-snapshot-batch"
    >
      {m.reader_snapshot_batch({ count: pending.length })}
    </Button>
  {/if}
</div>

<style>
  .import {
    display: grid;
    gap: 0.875rem;
    width: min(24rem, 100%);
    padding: 0.25rem;
  }

  .pick {
    display: grid;
    gap: 0.25rem;
  }

  .pick-label {
    font-size: 0.875rem;
    font-weight: 600;
  }

  .pick-hint {
    margin: 0;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
  }

  .pick input {
    max-width: 100%;
    font-size: 0.875rem;
  }

  .outcome {
    font-size: 0.875rem;
  }
</style>
