<!--
  Bounded Anki `.tsv` import and export dialog. Exports remain available even
  when the organization's plan disables new FSRS mutations; UTF-8 BOM export
  is toggled explicitly for Excel on Windows.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import UploadIcon from '@lucide/svelte/icons/upload';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { saveBlob } from '$lib/save.ts';
  import type { FsrsStore } from '$lib/state/fsrs.svelte.ts';
  import type { AnkiImportResult } from '$lib/state/fsrs-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  interface Props {
    open?: boolean;
    store: FsrsStore;
    workspaceId: string;
    deckContainerId?: string | undefined;
    onImported?: (() => void) | undefined;
  }

  let {
    open = $bindable(false),
    store,
    workspaceId,
    deckContainerId,
    onImported,
  }: Props = $props();

  const uid = $props.id();
  let includeBom = $state(true);
  let tsvContent = $state('');
  let exportStatus = $state('');
  let importResult = $state<AnkiImportResult | undefined>(undefined);
  let importError = $state('');
  let working = $state(false);

  async function runExport(): Promise<void> {
    if (working) return;
    working = true;
    exportStatus = '';
    try {
      const file = await store.exportTsv(workspaceId, { deckContainerId, bom: includeBom });
      if (!file) return;
      saveBlob(file.bytes, file.name);
      exportStatus = m.fsrs_tsv_exported({ name: file.name });
    } finally {
      working = false;
    }
  }

  async function onFilePicked(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    tsvContent = await file.text();
    importError = '';
  }

  async function runImport(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (working || !store.canUseFsrs) return;
    if (tsvContent.trim() === '') {
      importError = m.fsrs_tsv_import_empty();
      return;
    }
    working = true;
    importError = '';
    importResult = undefined;
    try {
      const result = await store.importTsv(workspaceId, {
        content: tsvContent,
        deckContainerId: deckContainerId ?? null,
      });
      if (!result) return;
      importResult = result;
      if (result.importedCount > 0) {
        tsvContent = '';
        onImported?.();
      }
    } finally {
      working = false;
    }
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    class="max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] max-w-xl overflow-y-auto"
    data-testid="fsrs-tsv-dialog"
  >
    <Dialog.Header>
      <Dialog.Title>{m.fsrs_tsv_title()}</Dialog.Title>
    </Dialog.Header>

    <div class="flex flex-col gap-5">
      <section class="flex flex-col gap-2.5 rounded-lg border bg-muted/20 p-3.5">
        <h3 class="text-sm font-semibold text-foreground">{m.fsrs_tsv_export_heading()}</h3>
        <p class="text-xs text-muted-foreground">{m.fsrs_tsv_export_hint()}</p>
        <label class="flex items-center gap-2 text-xs text-foreground">
          <input
            type="checkbox"
            bind:checked={includeBom}
            data-testid="fsrs-tsv-bom"
            class="size-4 rounded border-input-border accent-primary"
          />
          <span>{m.fsrs_tsv_export_bom()}</span>
        </label>
        <div class="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={working}
            class="gap-1.5 roomy:min-h-touch"
            data-testid="fsrs-tsv-export-button"
            onclick={() => void runExport()}
          >
            <DownloadIcon class="size-3.5" aria-hidden="true" />
            {m.fsrs_tsv_export_button()}
          </Button>
          {#if exportStatus}
            <span
              class="text-xs text-muted-foreground"
              role="status"
              data-testid="fsrs-tsv-exported"
            >
              {exportStatus}
            </span>
          {/if}
        </div>
      </section>

      <form
        class="flex flex-col gap-2.5 rounded-lg border bg-muted/20 p-3.5"
        onsubmit={(event) => void runImport(event)}
      >
        <h3 class="text-sm font-semibold text-foreground">{m.fsrs_tsv_import_heading()}</h3>
        <p class="text-xs text-muted-foreground">{m.fsrs_tsv_import_hint()}</p>

        <div class="flex flex-wrap items-center gap-2">
          <label
            for="{uid}-file"
            class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-border bg-background px-2.5 py-1.5 text-xs font-medium text-foreground hover:bg-muted"
          >
            <UploadIcon class="size-3.5" aria-hidden="true" />
            <span>{m.fsrs_tsv_import_file()}</span>
            <input
              id="{uid}-file"
              type="file"
              accept=".tsv,.txt,text/tab-separated-values,text/plain"
              disabled={working || !store.canUseFsrs}
              class="sr-only"
              data-testid="fsrs-tsv-file-input"
              onchange={(event) => void onFilePicked(event)}
            />
          </label>
        </div>

        <textarea
          bind:value={tsvContent}
          rows="5"
          disabled={working || !store.canUseFsrs}
          placeholder={m.fsrs_tsv_import_placeholder()}
          data-testid="fsrs-tsv-textarea"
          class="w-full resize-y rounded-md border border-input-border bg-background px-3 py-2 font-mono text-xs text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:opacity-50"
        ></textarea>

        {#if importError}
          <p class="text-xs text-destructive" role="alert" data-testid="fsrs-tsv-import-error">
            {importError}
          </p>
        {/if}

        {#if importResult}
          <div
            class="flex flex-col gap-1 rounded-md border bg-background px-3 py-2 text-xs text-foreground"
            role="status"
            data-testid="fsrs-tsv-import-summary"
          >
            <p class="font-medium">
              {m.fsrs_tsv_import_summary({
                imported: importResult.importedCount,
                skipped: importResult.skippedCount,
              })}
            </p>
            {#if importResult.warnings.length > 0}
              <ul class="list-disc pl-4 text-muted-foreground">
                {#each importResult.warnings.slice(0, 5) as warning (warning)}
                  <li>{warning}</li>
                {/each}
              </ul>
            {/if}
          </div>
        {/if}

        <div class="flex justify-end">
          <Button
            type="submit"
            size="sm"
            disabled={working || !store.canUseFsrs}
            class="roomy:min-h-touch"
            data-testid="fsrs-tsv-import-submit"
          >
            {m.fsrs_tsv_import_button()}
          </Button>
        </div>
      </form>
    </div>
  </Dialog.Content>
</Dialog.Root>
