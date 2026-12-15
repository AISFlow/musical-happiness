<!--
  Modal dialog for importing BibTeX (`.bib`) or RIS (`.ris`) bibliography
  references into the caller's private library via `POST /library/import/bibliography`.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BibliographyFormat, ImportBibliographyResponse } from '$lib/state/library-types.ts';
  import type { LibraryStore } from '$lib/state/library.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  interface Props {
    open?: boolean;
    store: LibraryStore;
    onImported?: ((result: ImportBibliographyResponse) => void) | undefined;
  }

  let { open = $bindable(false), store, onImported }: Props = $props();

  const uid = $props.id();
  let format = $state<'auto' | BibliographyFormat>('auto');
  let text = $state('');
  let summary = $state<ImportBibliographyResponse | undefined>(undefined);
  let errorText = $state('');

  $effect(() => {
    if (!open) return;
    untrack(() => {
      format = 'auto';
      text = '';
      summary = undefined;
      errorText = '';
    });
  });

  async function onPickFile(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    try {
      text = await file.text();
      if (file.name.toLowerCase().endsWith('.ris')) format = 'ris';
      else if (file.name.toLowerCase().endsWith('.bib')) format = 'bibtex';
      errorText = '';
    } catch {
      errorText = m.library_import_read_failed();
    }
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (text.trim() === '') {
      errorText = m.library_import_empty();
      return;
    }
    errorText = '';
    const res = await store.importBibliography(text, format === 'auto' ? undefined : format);
    if (!res) {
      errorText = store.actionError || m.library_action_failed();
      return;
    }
    summary = res;
    onImported?.(res);
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content class="max-w-lg" data-testid="library-import-dialog">
    <Dialog.Header>
      <Dialog.Title>{m.library_import_title()}</Dialog.Title>
      <Dialog.Description>{m.library_import_description()}</Dialog.Description>
    </Dialog.Header>

    <form class="flex flex-col gap-3" onsubmit={submit}>
      <div class="flex flex-wrap items-center gap-2">
        <label for="{uid}-format" class="text-xs font-medium text-foreground">
          {m.library_import_format()}
        </label>
        <select
          id="{uid}-format"
          bind:value={format}
          data-testid="library-import-format"
          class="min-h-9 min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
        >
          <option value="auto">{m.library_import_format_auto()}</option>
          <option value="bibtex">BibTeX (.bib)</option>
          <option value="ris">RIS (.ris)</option>
        </select>

        <label class="ml-auto cursor-pointer text-xs font-medium text-primary underline">
          <span>{m.library_import_choose_file()}</span>
          <input
            type="file"
            accept=".bib,.ris,text/plain"
            class="sr-only"
            data-testid="library-import-file"
            onchange={onPickFile}
          />
        </label>
      </div>

      <label for="{uid}-text" class="text-xs font-medium text-foreground">
        {m.library_import_paste_label()}
      </label>
      <textarea
        id="{uid}-text"
        bind:value={text}
        rows="7"
        placeholder={m.library_import_placeholder()}
        data-testid="library-import-textarea"
        class="w-full resize-y rounded-md border border-input-border bg-background px-3 py-2 font-mono text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm"
      ></textarea>

      {#if summary}
        <p
          class="rounded-md border bg-muted/30 px-3 py-2 text-xs text-foreground"
          role="status"
          data-testid="library-import-summary"
        >
          {m.library_import_result({
            imported: String(summary.imported),
            updated: String(summary.updated),
            skipped: String(summary.skipped),
          })}
        </p>
      {/if}

      {#if errorText}
        <p class="text-xs text-destructive" role="alert" data-testid="library-import-error">
          {errorText}
        </p>
      {/if}

      <Dialog.Footer>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          class="roomy:min-h-touch"
          onclick={() => {
            open = false;
          }}
        >
          {m.shared_cancel()}
        </Button>
        <Button
          type="submit"
          size="sm"
          disabled={store.busy}
          class="roomy:min-h-touch"
          data-testid="library-import-submit"
        >
          {m.library_import_submit()}
        </Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>
