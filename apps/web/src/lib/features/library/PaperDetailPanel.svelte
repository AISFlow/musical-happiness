<!--
  Detail pane for a selected library paper or DAV PDF: metadata, owner visibility
  toggle (private by default ↔ shared to workspace), bounded page reader,
  permission-filtered Lab Citation Backlinks, and inline "Cite to Card" picker.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  /**
   * The button that copies a citation, fetched apart: a module the library's page held
   * that another chunk holds too would be named beside the page in the shell.
   */
  const citationCopyChunk = new LazyChunk(() => import('./CitationCopy.svelte'));

  /** "Similar papers in library", fetched apart once a paper with a file is open. */
  const similarPapersChunk = new LazyChunk(() => import('./SimilarPapers.svelte'));
</script>

<script lang="ts">
  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import DownloadIcon from '@lucide/svelte/icons/download';
  import GlobeIcon from '@lucide/svelte/icons/globe';
  import Link2Icon from '@lucide/svelte/icons/link-2';
  import LockIcon from '@lucide/svelte/icons/lock';
  import QuoteIcon from '@lucide/svelte/icons/quote';
  import { untrack } from 'svelte';

  import { PAPERS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isOwnSpace, type CardSummary } from '$lib/state/backend.ts';
  import type { PaperBacklinkView } from '$lib/state/library-types.ts';
  import { PAGE_WINDOW, type LibraryStore } from '$lib/state/library.svelte.ts';
  import { isGuest } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import PaperAnnotationsSection from './PaperAnnotationsSection.svelte';
  import { formatAuthors, pieceLabel } from './snippet.ts';

  interface Props {
    workspace: Workspace;
    store: LibraryStore;
    onOpenBacklink: (backlink: PaperBacklinkView) => void;
    onBack?: (() => void) | undefined;
  }

  let { workspace, store, onOpenBacklink, onBack }: Props = $props();

  const item = $derived(store.detail?.item);
  const backlinks = $derived(
    store.selected?.kind === 'item' ? (store.detail?.backlinks ?? []) : store.fileBacklinks,
  );
  const heading = $derived(
    item?.title ||
      item?.fileName ||
      item?.citekey ||
      (store.selected?.kind === 'file' ? store.selected.title : item?.itemKey) ||
      m.library_untitled(),
  );
  /** Whether the pieces of the indexed file are pages or passages, as the server read it. */
  const pieceKind = $derived(
    item?.pieceKind ?? (store.selected?.kind === 'file' ? store.selected.pieceKind : undefined),
  );
  $effect(() => {
    if (item?.citekey) citationCopyChunk.load();
  });
  /** The open paper, where it has a file to be like others: a space of a person has none. */
  const similarOf = $derived(
    store.selected &&
      (store.selected.kind === 'file' || Boolean(store.selected.davNodeId || item?.davNodeId)) &&
      !isOwnSpace(workspace.info)
      ? store.selected
      : undefined,
  );
  $effect(() => {
    if (similarOf) similarPapersChunk.load();
  });

  /** The citation the browser last refused to copy: said until one is copied, for it alone. */
  let copyRefused = $state<string | undefined>(undefined);

  const canShareToWorkspace = $derived(Boolean(item?.isOwner && !isOwnSpace(workspace.info)));
  const boards = $derived(workspace.containers.filter((c) => c.kind === 'board' && !c.isTemplate));

  let citingOpen = $state(false);
  let boardId = $state('');
  let boardCards = $state.raw<CardSummary[]>([]);
  let cardId = $state('');
  let citePage = $state<number | null>(null);
  let citeQuote = $state('');
  let citeStatus = $state('');
  let cardsSeq = 0;

  const selectedKey = $derived(
    store.selected
      ? store.selected.kind === 'item'
        ? `${store.selected.ownerId}:${store.selected.libraryId}:${store.selected.itemKey}`
        : store.selected.davNodeId
      : '',
  );
  let lastSelectedKey = '';

  $effect(() => {
    if (selectedKey === lastSelectedKey) return;
    lastSelectedKey = selectedKey;
    untrack(() => {
      citingOpen = false;
      citeStatus = '';
      citePage = null;
      citeQuote = '';
      ++cardsSeq;
    });
  });

  async function pickBoard(nextBoardId: string): Promise<void> {
    boardId = nextBoardId;
    cardId = '';
    boardCards = [];
    if (!nextBoardId) return;
    const seq = ++cardsSeq;
    try {
      const list = await workspace.backend.cards(nextBoardId);
      if (seq !== cardsSeq) return;
      boardCards = list.filter((c) => !c.fields.isTemplate);
      cardId = boardCards[0]?.id ?? '';
    } catch {
      if (seq === cardsSeq) boardCards = [];
    }
  }

  function toggleCiteForm(): void {
    citingOpen = !citingOpen;
    citeStatus = '';
    if (citingOpen && !boardId && boards[0]) {
      void pickBoard(boards[0].id);
    }
  }

  async function submitCitation(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const sel = store.selected;
    if (!sel || !cardId) return;
    const parsed = typeof citePage === 'number' ? citePage : Number.NaN;
    const parsedPage =
      Number.isSafeInteger(parsed) &&
      parsed >= PAPERS.citationPageMin &&
      parsed <= PAPERS.citationPageMax
        ? parsed
        : null;
    const request =
      sel.kind === 'item'
        ? {
            ownerId: sel.ownerId,
            libraryId: sel.libraryId,
            itemKey: sel.itemKey,
            page: parsedPage,
            quote: citeQuote.trim() || null,
          }
        : {
            davNodeId: sel.davNodeId,
            page: parsedPage,
            quote: citeQuote.trim() || null,
          };
    const created = await store.citeToCard(cardId, request);
    if (created) {
      citePage = null;
      citeQuote = '';
      citingOpen = false;
      citeStatus = m.library_cited_done();
    }
  }
</script>

<section
  class="flex h-full min-h-0 flex-col overflow-y-auto p-4"
  data-testid="library-detail-panel"
>
  {#if !store.selected}
    <div class="grid flex-1 place-items-center text-center text-sm text-muted-foreground">
      <p>{m.library_select_hint()}</p>
    </div>
  {:else if store.detailStatus === 'loading'}
    <p class="text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
  {:else}
    <div class="flex flex-col gap-4">
      <div class="flex flex-wrap items-start justify-between gap-2 border-b pb-3">
        <div class="flex min-w-0 flex-1 flex-col gap-1">
          {#if onBack}
            <Button
              type="button"
              variant="ghost"
              size="sm"
              class="w-fit px-2 roomy:min-h-touch"
              data-testid="library-detail-back"
              onclick={onBack}
            >
              <ArrowLeftIcon class="size-4" />
              <span>{m.library_back_to_list()}</span>
            </Button>
          {/if}
          <h2 class="text-base font-semibold text-foreground" data-testid="library-detail-title">
            {heading}
          </h2>
          {#if item}
            <p class="text-xs text-muted-foreground">
              {[formatAuthors(item.authors), item.year ? String(item.year) : '', item.venue ?? '']
                .filter((part) => part !== '')
                .join(' · ')}
            </p>
            <div class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              {#if item.doi}<span>DOI: {item.doi}</span>{/if}
              {#if item.citekey}
                {@const cite = `[@${item.citekey}]`}
                <span class="flex items-center gap-1">
                  <code class="rounded bg-muted px-1.5 py-0.5" data-testid="library-citation">
                    {cite}
                  </code>
                  {#if citationCopyChunk.value}
                    {@const CitationCopy = citationCopyChunk.value}
                    <CitationCopy
                      {cite}
                      onCopied={() => {
                        copyRefused = undefined;
                      }}
                      onFailed={() => {
                        copyRefused = cite;
                      }}
                    />
                  {/if}
                </span>
                <!-- In the page with the citation: a live region that appears with its words is often not read. -->
                <span role="alert" class="text-destructive empty:hidden">
                  {copyRefused === cite ? m.library_copy_citation_failed({ citation: cite }) : ''}
                </span>
              {/if}
              <span data-testid="library-detail-visibility">
                {item.visibility === 'workspace'
                  ? m.library_visibility_shared()
                  : m.library_visibility_private()}
              </span>
            </div>
          {/if}
        </div>

        <div class="flex flex-wrap items-center gap-2">
          {#if canShareToWorkspace && item}
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={store.busy}
              class="roomy:min-h-touch"
              data-testid="library-visibility-toggle"
              onclick={() => {
                void store.setVisibility(
                  item,
                  item.visibility === 'workspace' ? 'owner' : 'workspace',
                );
              }}
            >
              {#if item.visibility === 'workspace'}
                <LockIcon class="size-4" />
                <span>{m.library_make_private()}</span>
              {:else}
                <GlobeIcon class="size-4" />
                <span>{m.library_share_workspace()}</span>
              {/if}
            </Button>
          {/if}
          {#each store.rekeyed.filter((each) => each.itemKey === item?.itemKey) as each (each.itemKey)}
            <p class="text-xs text-muted-foreground" role="status" data-testid="library-rekeyed">
              {m.library_rekeyed({ from: each.from, to: each.to })}
            </p>
          {/each}

          {#if (item?.canOpenFile && item.davNodeId) || store.selected.kind === 'file'}
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="roomy:min-h-touch"
              data-testid="library-download-file"
              onclick={() => {
                void store.downloadSelectedFile();
              }}
            >
              <DownloadIcon class="size-4" />
              <span>{m.library_download()}</span>
            </Button>
          {/if}

          {#if item}
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="roomy:min-h-touch"
              data-testid="library-export-item"
              onclick={() => {
                void store.exportBibliography('bibtex', item);
              }}
            >
              <DownloadIcon class="size-4" />
              <span>{m.library_export_bibtex()}</span>
            </Button>
          {/if}

          {#if boards.length > 0}
            <Button
              type="button"
              variant="secondary"
              size="sm"
              class="roomy:min-h-touch"
              data-testid="library-cite-toggle"
              onclick={toggleCiteForm}
            >
              <QuoteIcon class="size-4" />
              <span>{m.library_cite_to_card()}</span>
            </Button>
          {/if}
        </div>
      </div>

      {#if store.actionError}
        <p class="text-xs text-destructive" role="alert">{store.actionError}</p>
      {/if}
      {#if citeStatus}
        <p class="text-xs text-foreground" role="status" data-testid="library-cite-status">
          {citeStatus}
        </p>
      {/if}

      {#if citingOpen}
        <form
          class="flex flex-col gap-2 rounded-lg border bg-muted/30 p-3"
          data-testid="library-cite-form"
          onsubmit={submitCitation}
        >
          <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
            <select
              aria-label={m.library_cite_board()}
              value={boardId}
              data-testid="library-cite-board"
              class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
              onchange={(event) => {
                void pickBoard(event.currentTarget.value);
              }}
            >
              {#each boards as board (board.id)}
                <option value={board.id}>{board.title}</option>
              {/each}
            </select>
            <select
              aria-label={m.library_cite_card()}
              bind:value={cardId}
              data-testid="library-cite-card"
              class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
            >
              {#each boardCards as card (card.id)}
                <option value={card.id}>{card.title || card.id}</option>
              {/each}
            </select>
          </div>
          <div class="flex flex-wrap gap-2">
            <input
              type="number"
              min={PAPERS.citationPageMin}
              max={PAPERS.citationPageMax}
              bind:value={citePage}
              placeholder={m.library_cite_page_placeholder()}
              data-testid="library-cite-page"
              class="min-h-9 w-24 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
            />
            <input
              type="text"
              maxlength={PAPERS.citationQuoteMaxChars}
              bind:value={citeQuote}
              placeholder={m.library_cite_quote_placeholder()}
              data-testid="library-cite-quote"
              class="min-h-9 min-w-0 flex-1 rounded-md border border-input-border bg-background px-3 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
            />
            <Button
              type="submit"
              size="sm"
              disabled={!cardId || store.busy}
              class="roomy:min-h-touch"
              data-testid="library-cite-submit"
            >
              {m.library_cite_submit()}
            </Button>
          </div>
        </form>
      {/if}

      {#if similarOf && similarPapersChunk.value}
        {@const SimilarPapers = similarPapersChunk.value}
        <SimilarPapers {store} paper={similarOf} />
      {/if}

      <div class="flex flex-col gap-2" data-testid="library-backlinks-section">
        <h3 class="flex items-center gap-1.5 text-sm font-semibold text-foreground">
          <Link2Icon class="size-4" aria-hidden="true" />
          <span>{m.library_backlinks_title({ count: String(backlinks.length) })}</span>
        </h3>
        {#if backlinks.length === 0}
          <p class="text-xs text-muted-foreground">{m.library_backlinks_empty()}</p>
        {:else}
          <ul class="flex flex-col gap-1.5">
            {#each backlinks as link (link.citationId)}
              <li>
                <button
                  type="button"
                  data-testid="library-backlink-item"
                  class="flex w-full flex-col gap-0.5 rounded-md border bg-card px-3 py-2 text-left hover:bg-muted roomy:min-h-touch"
                  onclick={() => {
                    onOpenBacklink(link);
                  }}
                >
                  <span class="text-sm font-medium text-foreground">
                    {link.blockTitle || link.blockId}
                  </span>
                  <span class="text-xs text-muted-foreground">
                    {link.containerTitle}
                    {#if link.inline}· {m.library_backlink_inline()}{/if}
                    {#if link.pageNumber}· {pieceLabel(pieceKind, link.pageNumber)}{/if}
                    {#if link.quote}· “{link.quote}”{/if}
                  </span>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>

      {#if item && !isGuest(workspace)}
        <PaperAnnotationsSection {store} {item} />
      {/if}

      {#if store.pagesStatus === 'loading'}
        <p class="text-xs text-muted-foreground" role="status">{m.library_pages_loading()}</p>
      {:else if store.pagesStatus === 'failed'}
        <p class="text-xs text-destructive" role="alert" data-testid="library-pages-error">
          {store.pagesError || m.library_action_failed()}
        </p>
      {:else if store.pages && store.pages.pages.length > 0}
        <div class="flex flex-col gap-2" data-testid="library-pages-section">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <h3 class="text-sm font-semibold text-foreground">
              {m.library_pages_title({ total: String(store.pages.totalPages) })}
            </h3>
            <div class="flex items-center gap-1.5">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={store.pageFrom <= 1}
                onclick={() => {
                  void store.loadPages(Math.max(1, store.pageFrom - PAGE_WINDOW));
                }}
              >
                {m.library_pages_prev()}
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={store.nextPageFrom > store.pages.totalPages}
                onclick={() => {
                  void store.loadPages(store.nextPageFrom);
                }}
              >
                {m.library_pages_next()}
              </Button>
            </div>
          </div>
          {#each store.pages.pages as page (page.pageNumber)}
            <article class="rounded-md border bg-card p-3" data-testid="library-page-block">
              <p class="mb-1 text-xs font-medium text-muted-foreground">
                {pieceLabel(pieceKind, page.pageNumber)}
              </p>
              <p class="text-sm whitespace-pre-wrap text-foreground">{page.text}</p>
            </article>
          {/each}
        </div>
      {/if}
    </div>
  {/if}
</section>
