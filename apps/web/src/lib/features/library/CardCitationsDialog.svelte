<!--
  Modal dialog listing and managing paper citations on a board card
  (`GET/POST/DELETE /w/{workspaceId}/cards/{cardId}/citations`). Loaded lazily
  from `BoardCardDialog.svelte` so plain boards download zero library code.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import { untrack } from 'svelte';

  import { PAPERS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type {
    CitationTargetKind,
    LibraryItemView,
    PaperCitationView,
  } from '$lib/state/library-types.ts';
  import { describeError, triggerBlobDownload } from '$lib/state/library.svelte.ts';
  import { isGuest } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { formatAuthors } from './snippet.ts';

  interface Props {
    open?: boolean;
    workspace: Workspace;
    workspaceId: string;
    cardId?: string | undefined;
    /** Wiki page block ID when citing on a wiki page (`targetKind === 'wiki_page'`). */
    blockId?: string | undefined;
    /** The board or wiki container: used for citations on wiki pages and for exports. */
    containerId?: string | undefined;
    targetKind?: CitationTargetKind | undefined;
    canEdit: boolean;
    /** Runs citation mutations inside the container's join-on-write gate when supplied. */
    writeJoined?: (<T>(write: () => Promise<T>) => Promise<T>) | undefined;
  }

  let {
    open = $bindable(false),
    workspace,
    workspaceId,
    cardId,
    blockId,
    containerId,
    targetKind = 'card',
    canEdit,
    writeJoined,
  }: Props = $props();

  const isWikiPage = $derived(targetKind === 'wiki_page');
  const targetId = $derived(isWikiPage ? (blockId ?? '') : (cardId ?? ''));

  let citations = $state.raw<PaperCitationView[]>([]);
  let libraryItems = $state.raw<LibraryItemView[]>([]);
  let loading = $state(false);
  let saving = $state(false);
  let errorText = $state('');

  let selectedKey = $state('');
  let pageInput = $state<number | null>(null);
  let quoteInput = $state('');
  let seq = 0;

  const canPickLibraryItems = $derived(canEdit && !isGuest(workspace));

  $effect(() => {
    const loader = workspace.backend.library;
    const activeWorkspaceId = workspaceId;
    const activeContainerId = containerId;
    const activeTargetId = targetId;
    const wikiPage = isWikiPage;
    const allowPicker = canPickLibraryItems;
    const isOpen = open;
    const turn = ++seq;
    untrack(() => {
      selectedKey = '';
      pageInput = null;
      quoteInput = '';
      errorText = '';
      saving = false;
      citations = [];
      libraryItems = [];
    });
    if (!isOpen || !loader || !activeTargetId || (wikiPage && !activeContainerId)) {
      loading = false;
      return;
    }
    const stop = new AbortController();
    loading = true;
    void (async () => {
      try {
        const api = await loader();
        const [cites, list] = await Promise.all([
          wikiPage && activeContainerId
            ? (api.listBlockCitations?.(
                activeWorkspaceId,
                activeContainerId,
                activeTargetId,
                stop.signal,
              ) ?? Promise.resolve([]))
            : api.listCardCitations(activeWorkspaceId, activeTargetId, stop.signal),
          allowPicker
            ? api.listItems(activeWorkspaceId, { scope: 'all', limit: 100 }, stop.signal)
            : Promise.resolve({ items: [], total: 0 }),
        ]);
        if (turn !== seq) return;
        citations = cites;
        libraryItems = list.items;
        if (list.items[0]) {
          selectedKey = `${list.items[0].ownerId}|${list.items[0].libraryId}|${list.items[0].itemKey}`;
        }
      } catch (error: unknown) {
        if (turn === seq && !stop.signal.aborted) errorText = describeError(error);
      } finally {
        if (turn === seq) loading = false;
      }
    })();
    return () => {
      ++seq;
      stop.abort();
    };
  });

  async function addCitation(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const loader = workspace.backend.library;
    if (!loader || !selectedKey) return;
    const [ownerId, libraryId, itemKey] = selectedKey.split('|');
    if (!ownerId || !libraryId || !itemKey) return;
    const parsed = typeof pageInput === 'number' ? pageInput : Number.NaN;
    const page =
      Number.isSafeInteger(parsed) &&
      parsed >= PAPERS.citationPageMin &&
      parsed <= PAPERS.citationPageMax
        ? parsed
        : null;
    const turn = seq;
    const activeWorkspaceId = workspaceId;
    const activeContainerId = containerId;
    const activeTargetId = targetId;
    const wikiPage = isWikiPage;
    if (!activeTargetId || (wikiPage && !activeContainerId)) return;
    saving = true;
    errorText = '';
    try {
      const api = await loader();
      if (turn !== seq) return;
      const body = {
        ownerId,
        libraryId,
        itemKey,
        page,
        quote: quoteInput.trim() || null,
      };
      const run = <T,>(write: () => Promise<T>): Promise<T> =>
        writeJoined ? writeJoined(write) : write();
      const created = await run(() =>
        wikiPage && activeContainerId
          ? (api.createBlockCitation?.(
              activeWorkspaceId,
              activeContainerId,
              activeTargetId,
              body,
            ) ?? Promise.resolve(undefined))
          : api.createCardCitation(activeWorkspaceId, activeTargetId, body),
      );
      if (turn !== seq || !created) return;
      citations = [...citations, created];
      pageInput = null;
      quoteInput = '';
    } catch (error: unknown) {
      if (turn === seq) errorText = describeError(error);
    } finally {
      if (turn === seq) saving = false;
    }
  }

  /** Saves what the card or wiki page cites (`[@key]`): a `.bib`, or the ZIP for Overleaf. */
  async function exportCited(board: string, kind: 'bibtex' | 'overleaf'): Promise<void> {
    const loader = workspace.backend.library;
    if (!loader || !targetId) return;
    errorText = '';
    try {
      const api = await loader();
      const file =
        kind === 'overleaf'
          ? await api.exportOverleaf(workspaceId, board, targetId)
          : await api.exportCited(workspaceId, board, targetId, 'bibtex');
      triggerBlobDownload(file.bytes, file.name);
    } catch (error: unknown) {
      errorText = describeError(error);
    }
  }

  async function removeCitation(citationId: string): Promise<void> {
    const loader = workspace.backend.library;
    if (!loader) return;
    const turn = seq;
    const activeWorkspaceId = workspaceId;
    const activeContainerId = containerId;
    const activeTargetId = targetId;
    const wikiPage = isWikiPage;
    if (!activeTargetId || (wikiPage && !activeContainerId)) return;
    saving = true;
    errorText = '';
    try {
      const api = await loader();
      if (turn !== seq) return;
      const run = <T,>(write: () => Promise<T>): Promise<T> =>
        writeJoined ? writeJoined(write) : write();
      await run(() =>
        wikiPage && activeContainerId
          ? (api.deleteBlockCitation?.(
              activeWorkspaceId,
              activeContainerId,
              activeTargetId,
              citationId,
            ) ?? Promise.resolve())
          : api.deleteCardCitation(activeWorkspaceId, activeTargetId, citationId),
      );
      if (turn !== seq) return;
      citations = citations.filter((c) => c.id !== citationId);
    } catch (error: unknown) {
      if (turn === seq) errorText = describeError(error);
    } finally {
      if (turn === seq) saving = false;
    }
  }

  async function downloadCitedFile(davNodeId: string): Promise<void> {
    const loader = workspace.backend.library;
    if (!loader) return;
    const turn = seq;
    const activeWorkspaceId = workspaceId;
    try {
      const api = await loader();
      if (turn !== seq) return;
      const file = await api.downloadFile(activeWorkspaceId, davNodeId);
      if (turn !== seq) return;
      triggerBlobDownload(file.bytes, file.name);
    } catch (error: unknown) {
      if (turn === seq) errorText = describeError(error);
    }
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content class="max-w-lg" data-testid="card-citations-dialog">
    <Dialog.Header>
      <Dialog.Title>
        {isWikiPage ? m.library_page_citations_title() : m.library_card_citations_title()}
      </Dialog.Title>
      <Dialog.Description>
        {isWikiPage
          ? m.library_page_citations_description()
          : m.library_card_citations_description()}
      </Dialog.Description>
    </Dialog.Header>

    <div class="flex max-h-80 flex-col gap-3 overflow-y-auto">
      {#if loading}
        <p class="text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
      {:else if citations.length === 0}
        <p class="text-sm text-muted-foreground" data-testid="card-citations-empty">
          {isWikiPage ? m.library_page_citations_empty() : m.library_card_citations_empty()}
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
                  {cite.title || cite.citekey || m.library_untitled()}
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

      {#if canPickLibraryItems && libraryItems.length > 0}
        <form
          class="flex flex-col gap-2 border-t pt-3"
          data-testid="card-citation-add-form"
          onsubmit={addCitation}
        >
          <select
            aria-label={m.library_citation_pick_paper()}
            bind:value={selectedKey}
            data-testid="card-citation-paper-select"
            class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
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
              min={PAPERS.citationPageMin}
              max={PAPERS.citationPageMax}
              bind:value={pageInput}
              placeholder={m.library_cite_page_placeholder()}
              data-testid="card-citation-page-input"
              class="min-h-9 w-24 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
            />
            <input
              type="text"
              maxlength={PAPERS.citationQuoteMaxChars}
              bind:value={quoteInput}
              placeholder={m.library_cite_quote_placeholder()}
              data-testid="card-citation-quote-input"
              class="min-h-9 min-w-0 flex-1 rounded-md border border-input-border bg-background px-3 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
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

      {#if containerId && !isGuest(workspace)}
        {@const board = containerId}
        <div class="flex flex-wrap gap-2 border-t pt-3">
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="roomy:min-h-touch"
            data-testid="card-citation-export-cited"
            onclick={() => {
              void exportCited(board, 'bibtex');
            }}
          >
            <DownloadIcon class="size-4" />
            <span>{m.library_card_export_cited()}</span>
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="roomy:min-h-touch"
            data-testid="card-citation-export-overleaf"
            onclick={() => {
              void exportCited(board, 'overleaf');
            }}
          >
            <DownloadIcon class="size-4" />
            <span>{m.library_card_export_overleaf()}</span>
          </Button>
        </div>
      {/if}

      {#if errorText}
        <p class="text-xs text-destructive" role="alert">{errorText}</p>
      {/if}
    </div>
  </Dialog.Content>
</Dialog.Root>
