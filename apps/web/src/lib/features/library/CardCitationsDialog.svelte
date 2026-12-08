<!--
  Modal dialog listing and managing paper citations on a board card
  (`GET/POST/DELETE /w/{workspaceId}/cards/{cardId}/citations`). Loaded lazily
  from `BoardCardDialog.svelte` so plain boards download zero library code.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { LibraryItemView, PaperCitationView } from '$lib/state/library-types.ts';
  import { describeError } from '$lib/state/library.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { formatAuthors } from './snippet.ts';

  interface Props {
    open?: boolean;
    workspace: Workspace;
    workspaceId: string;
    cardId: string;
    canEdit: boolean;
  }

  let { open = $bindable(false), workspace, workspaceId, cardId, canEdit }: Props = $props();

  let citations = $state.raw<PaperCitationView[]>([]);
  let libraryItems = $state.raw<LibraryItemView[]>([]);
  let loading = $state(false);
  let saving = $state(false);
  let errorText = $state('');

  let selectedKey = $state('');
  let pageInput = $state<number | null>(null);
  let quoteInput = $state('');
  let seq = 0;

  $effect(() => {
    const loader = workspace.backend.library;
    if (!open || !loader) return;
    const turn = ++seq;
    const stop = new AbortController();
    loading = true;
    errorText = '';
    void (async () => {
      try {
        const api = await loader();
        const [cites, list] = await Promise.all([
          api.listCardCitations(workspaceId, cardId, stop.signal),
          canEdit
            ? api.listItems(workspaceId, { scope: 'all', limit: 100 }, stop.signal)
            : Promise.resolve({ items: [], total: 0 }),
        ]);
        if (turn !== seq) return;
        citations = cites;
        libraryItems = list.items;
        if (!selectedKey && list.items[0]) {
          selectedKey = `${list.items[0].ownerId}|${list.items[0].libraryId}|${list.items[0].itemKey}`;
        }
      } catch (error: unknown) {
        if (turn === seq && !stop.signal.aborted) errorText = describeError(error);
      } finally {
        if (turn === seq) loading = false;
      }
    })();
    return () => {
      stop.abort();
    };
  });

  async function addCitation(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const loader = workspace.backend.library;
    if (!loader || !selectedKey) return;
    const [ownerId, libraryId, itemKey] = selectedKey.split('|');
    if (!ownerId || !libraryId || !itemKey) return;
    const parsed = Number.parseInt(String(pageInput ?? '').trim(), 10);
    const page = Number.isInteger(parsed) && parsed > 0 ? parsed : null;
    saving = true;
    errorText = '';
    try {
      const api = await loader();
      const created = await api.createCardCitation(workspaceId, cardId, {
        ownerId,
        libraryId,
        itemKey,
        page,
        quote: quoteInput.trim() || null,
      });
      citations = [created, ...citations];
      pageInput = null;
      quoteInput = '';
    } catch (error: unknown) {
      errorText = describeError(error);
    } finally {
      saving = false;
    }
  }

  async function removeCitation(citationId: string): Promise<void> {
    const loader = workspace.backend.library;
    if (!loader) return;
    saving = true;
    errorText = '';
    try {
      const api = await loader();
      await api.deleteCardCitation(workspaceId, cardId, citationId);
      citations = citations.filter((c) => c.id !== citationId);
    } catch (error: unknown) {
      errorText = describeError(error);
    } finally {
      saving = false;
    }
  }

  async function downloadCitedFile(davNodeId: string): Promise<void> {
    const loader = workspace.backend.library;
    if (!loader) return;
    try {
      const api = await loader();
      const file = await api.downloadFile(workspaceId, davNodeId);
      const url = URL.createObjectURL(file.bytes);
      const link = document.createElement('a');
      link.href = url;
      link.download = file.name;
      link.click();
      setTimeout(() => {
        URL.revokeObjectURL(url);
      }, 10_000);
    } catch (error: unknown) {
      errorText = describeError(error);
    }
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content class="max-w-lg" data-testid="card-citations-dialog">
    <Dialog.Header>
      <Dialog.Title>{m.library_card_citations_title()}</Dialog.Title>
      <Dialog.Description>{m.library_card_citations_description()}</Dialog.Description>
    </Dialog.Header>

    <div class="flex max-h-80 flex-col gap-3 overflow-y-auto">
      {#if loading}
        <p class="text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
      {:else if citations.length === 0}
        <p class="text-sm text-muted-foreground" data-testid="card-citations-empty">
          {m.library_card_citations_empty()}
        </p>
      {:else}
        <ul class="flex flex-col gap-2" data-testid="card-citations-list">
          {#each citations as cite (cite.id)}
            <li
              class="flex items-start justify-between gap-2 rounded-md border bg-card p-3"
              data-testid="card-citation-item"
            >
              <div class="min-w-0 flex-1">
                <p class="text-sm font-medium text-foreground">
                  {cite.title || cite.citekey || cite.id}
                </p>
                <p class="text-xs text-muted-foreground">
                  {[
                    formatAuthors(cite.authors),
                    cite.year ? String(cite.year) : '',
                    cite.page ? `p.${String(cite.page)}` : '',
                  ]
                    .filter((part) => part !== '')
                    .join(' · ')}
                </p>
                {#if cite.quote}
                  <p class="mt-1 text-xs text-foreground">“{cite.quote}”</p>
                {/if}
              </div>
              <div class="flex shrink-0 items-center gap-1">
                {#if cite.canOpenFile && cite.davNodeId}
                  {@const fileNodeId = cite.davNodeId}
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    aria-label={m.library_download()}
                    onclick={() => {
                      void downloadCitedFile(fileNodeId);
                    }}
                  >
                    <DownloadIcon class="size-4" />
                  </Button>
                {/if}
                {#if canEdit}
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    disabled={saving}
                    aria-label={m.library_citation_remove()}
                    data-testid="card-citation-delete"
                    onclick={() => {
                      void removeCitation(cite.id);
                    }}
                  >
                    <Trash2Icon class="size-4" />
                  </Button>
                {/if}
              </div>
            </li>
          {/each}
        </ul>
      {/if}

      {#if canEdit && libraryItems.length > 0}
        <form
          class="flex flex-col gap-2 border-t pt-3"
          data-testid="card-citation-add-form"
          onsubmit={addCitation}
        >
          <select
            aria-label={m.library_citation_pick_paper()}
            bind:value={selectedKey}
            data-testid="card-citation-paper-select"
            class="min-h-9 rounded-md border border-input-border bg-background px-2 text-sm text-foreground"
          >
            {#each libraryItems as item (`${item.ownerId}|${item.libraryId}|${item.itemKey}`)}
              <option value={`${item.ownerId}|${item.libraryId}|${item.itemKey}`}>
                {item.title || item.fileName || item.citekey || item.itemKey}
              </option>
            {/each}
          </select>
          <div class="flex flex-wrap gap-2">
            <input
              type="number"
              min="1"
              max="100000"
              bind:value={pageInput}
              placeholder={m.library_cite_page_placeholder()}
              data-testid="card-citation-page-input"
              class="min-h-9 w-24 rounded-md border border-input-border bg-background px-2 text-sm text-foreground"
            />
            <input
              type="text"
              maxlength="2000"
              bind:value={quoteInput}
              placeholder={m.library_cite_quote_placeholder()}
              data-testid="card-citation-quote-input"
              class="min-h-9 min-w-0 flex-1 rounded-md border border-input-border bg-background px-3 text-sm text-foreground"
            />
            <Button
              type="submit"
              size="sm"
              disabled={saving || !selectedKey}
              class="roomy:min-h-touch"
              data-testid="card-citation-add-submit"
            >
              {m.library_cite_submit()}
            </Button>
          </div>
        </form>
      {/if}

      {#if errorText}
        <p class="text-xs text-destructive" role="alert">{errorText}</p>
      {/if}
    </div>
  </Dialog.Content>
</Dialog.Root>
