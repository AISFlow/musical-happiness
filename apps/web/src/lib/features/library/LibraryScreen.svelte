<!--
  Workspace Paper RAG Library view (`/w/{workspaceId}/library`): scope tabs
  (`All` / `My Items` / `Shared`), page-level Korean & multilingual search with
  NFC snippet highlighting, 1-click DOI/arXiv ingest, `.bib`/`.ris` import,
  and responsive master-detail layout down to 390px viewports.
-->
<script lang="ts">
  import { tick, untrack, type Snippet } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import BookOpenIcon from '@lucide/svelte/icons/book-open';
  import DownloadIcon from '@lucide/svelte/icons/download';
  import EllipsisIcon from '@lucide/svelte/icons/ellipsis';
  import FileUpIcon from '@lucide/svelte/icons/file-up';
  import GlobeIcon from '@lucide/svelte/icons/globe';
  import LockIcon from '@lucide/svelte/icons/lock';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import SearchIcon from '@lucide/svelte/icons/search';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isOwnSpace } from '$lib/state/backend.ts';
  import type {
    IngestStatus,
    LibraryApi,
    LibraryItemView,
    PaperBacklinkView,
    PaperScope,
  } from '$lib/state/library-types.ts';
  import { LibraryStore } from '$lib/state/library.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import BibliographyImportDialog from './BibliographyImportDialog.svelte';
  import './library-screen.css';
  import PaperDetailPanel from './PaperDetailPanel.svelte';
  import { takePaperJump } from '$lib/state/paper-jump.svelte.ts';
  import { formatAuthors, pieceLabel, searchHitKey, sliceHighlightedSnippet } from './snippet.ts';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    loadApi: () => Promise<LibraryApi>;
    onOpenBacklink: (backlink: PaperBacklinkView) => void;
    /** Beside the import button: the Migration Hub's link for an EndNote library. */
    quickImport?: Snippet | undefined;
  }

  let { workspace, workspaceId, loadApi, onOpenBacklink, quickImport }: Props = $props();

  const store = $derived.by(() => new LibraryStore(workspaceId, loadApi));
  const splitPane = new MediaQuery('min-width: 48rem');
  let searchInput = $state('');
  let identifierInput = $state('');
  let importOpen = $state(false);
  let mobileDetailOpen = $state(false);
  let pendingDetailFocus = $state(false);
  let ingestNotice = $state('');
  let headingRef = $state<HTMLHeadingElement | null>(null);
  let detailPane = $state<HTMLDivElement | null>(null);
  let lastRowButton: HTMLElement | null = null;

  $effect(() => {
    const active = store;
    let open = true;
    void active.loadList('all');
    // A paper a citation's preview asked for (requested.ts), opened at once. Fetched
    // apart: a module the preview and this screen both held would be a chunk of its
    // own, named in the shell beside the library's page.
    void import('./requested.ts')
      .then(({ takeRequestedPaper }) => {
        const asked = open ? takeRequestedPaper(active.workspaceId) : undefined;
        if (!asked) return;
        void active.openSelection({ kind: 'item', ...asked });
        mobileDetailOpen = true;
      })
      // dropped: a requested paper whose module cannot load is not opened; the library still is
      .catch(() => undefined);
    return () => {
      open = false;
      active.dispose();
    };
  });

  // A paper the search chose: opened at its page, once, whether the library was shown already or not.
  $effect(() => {
    const jump = takePaperJump(workspaceId);
    if (!jump) return;
    untrack(() => {
      mobileDetailOpen = true;
      void store.openSelection(jump.ref, jump.page);
    });
  });

  function switchScope(next: PaperScope): void {
    void store.loadList(next);
    if (searchInput.trim() !== '') void store.runSearch(searchInput);
  }

  function submitSearch(event: SubmitEvent): void {
    event.preventDefault();
    void store.runSearch(searchInput);
  }

  const canIngestIdentifier = $derived(!isOwnSpace(workspace.info));

  async function submitIdentifier(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!canIngestIdentifier) return;
    const id = identifierInput.trim();
    if (!id) return;
    const active = store;
    ingestNotice = '';
    const res = await active.ingestIdentifier(id);
    if (res && active === store) {
      identifierInput = '';
      mobileDetailOpen = true;
      ingestNotice = res.pdfQueued ? m.library_ingest_queued() : m.library_ingest_metadata_only();
    }
  }

  function statusLabel(status: IngestStatus): string {
    switch (status) {
      case 'done':
        return m.library_status_done();
      case 'pending':
      case 'running':
        return m.library_status_indexing();
      case 'skipped':
        return m.library_status_skipped();
      case 'dead_letter':
        return m.library_status_failed();
      default:
        return '';
    }
  }

  const EXPORT_FORMATS = ['bibtex', 'ris'] as const;
  let exportMenuOpen = $state(false);
  const overflowActions = $derived<MenuAction[]>(
    EXPORT_FORMATS.map((format) => ({
      id: `library-export-${format}`,
      label: format === 'ris' ? m.library_export_ris() : m.library_export_bibtex(),
      icon: DownloadIcon,
      disabled: store.items.length === 0,
      run: () => void store.exportBibliography(format),
    })),
  );

  function isSelectedItem(item: LibraryItemView): boolean {
    const sel = store.selected;
    return (
      sel?.kind === 'item' &&
      sel.ownerId === item.ownerId &&
      sel.libraryId === item.libraryId &&
      sel.itemKey === item.itemKey
    );
  }

  const showingSearch = $derived(store.searchStatus !== 'idle');

  async function focusDetailPane(onlyPromote = false): Promise<void> {
    await tick();
    if (!mobileDetailOpen || splitPane.current || !detailPane) return;
    const active = document.activeElement;
    if (onlyPromote) {
      const stillOnFallback =
        active === detailPane || active === lastRowButton || active === document.body;
      if (!stillOnFallback) return;
    } else if (detailPane.contains(active) && active !== detailPane) {
      pendingDetailFocus = false;
      return;
    }
    const preferred =
      detailPane.querySelector<HTMLElement>('[data-testid="library-detail-back"]') ??
      detailPane.querySelector<HTMLElement>('[data-testid="library-detail-title"]');
    if (preferred) {
      pendingDetailFocus = false;
      if (!preferred.hasAttribute('tabindex') && preferred.tagName !== 'BUTTON') {
        preferred.setAttribute('tabindex', '-1');
      }
      preferred.focus({ preventScroll: true });
      return;
    }
    if (active !== detailPane) detailPane.focus({ preventScroll: true });
  }

  function openDetailFrom(trigger: EventTarget | null): void {
    lastRowButton = trigger instanceof HTMLElement ? trigger : null;
    mobileDetailOpen = true;
    if (!splitPane.current) {
      pendingDetailFocus = true;
      void focusDetailPane(false);
    }
  }

  function backToList(): void {
    mobileDetailOpen = false;
    pendingDetailFocus = false;
    void tick().then(() => {
      if (lastRowButton?.isConnected) lastRowButton.focus();
      else headingRef?.focus();
    });
  }

  $effect(() => {
    if (!pendingDetailFocus || !mobileDetailOpen || splitPane.current) return;
    if (!store.selected || store.detailStatus === 'loading') return;
    pendingDetailFocus = false;
    void focusDetailPane(true);
  });
</script>

{#snippet listSkeleton(count: number)}
  <div class="flex flex-col gap-2" role="status" data-testid="library-skeleton">
    <span class="sr-only">{m.app_loading()}</span>
    {#each Array.from({ length: count }, (_, i) => i) as slot (slot)}
      <div class="grid animate-pulse gap-2 rounded-lg border p-3" aria-hidden="true">
        <div class="h-4 w-48 rounded bg-muted"></div>
        <div class="h-4 w-36 rounded bg-muted/60"></div>
      </div>
    {/each}
  </div>
{/snippet}

<div
  class="flex h-full min-h-0 flex-col overflow-hidden bg-background"
  data-testid="library-screen"
>
  <header class="flex shrink-0 flex-col gap-3 border-b px-4 py-3">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex min-w-0 items-center gap-2">
        <BookOpenIcon class="size-5 shrink-0 text-foreground" aria-hidden="true" />
        <h1
          bind:this={headingRef}
          tabindex="-1"
          class="truncate text-lg font-semibold text-foreground outline-none"
        >
          {m.library_title()}
        </h1>
        {#if store.total > 0}
          <span
            class="shrink-0 rounded-full bg-muted px-2 py-0.5 text-xs text-muted-foreground tabular-nums"
            data-testid="library-total-count"
          >
            {store.total}
          </span>
        {/if}
      </div>
      <div class="flex shrink-0 flex-wrap items-center gap-1.5">
        {@render quickImport?.()}
        <Button
          type="button"
          size="sm"
          class="roomy:min-h-touch"
          data-testid="library-open-import"
          onclick={() => {
            importOpen = true;
          }}
        >
          <FileUpIcon class="size-4" aria-hidden="true" />
          <span>{m.library_import_button()}</span>
        </Button>
        <ActionMenu
          bind:open={exportMenuOpen}
          title={m.library_title()}
          actions={overflowActions}
          align="end"
        >
          {#snippet trigger(props: Record<string, unknown>)}
            <IconButton {...props} label={m.shared_more()} data-testid="library-more-menu">
              <EllipsisIcon />
            </IconButton>
          {/snippet}
        </ActionMenu>
      </div>
    </div>

    <div class="flex flex-col gap-2 sm:flex-row">
      <form class="flex min-w-0 flex-1 gap-2" onsubmit={submitSearch}>
        <div class="relative min-w-0 flex-1">
          <SearchIcon
            class="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground"
            aria-hidden="true"
          />
          <input
            type="search"
            bind:value={searchInput}
            placeholder={m.library_search_placeholder()}
            aria-label={m.library_search_placeholder()}
            data-testid="library-search-input"
            class="min-h-9 w-full rounded-md border border-input-border bg-background pr-3 pl-8 text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
          />
        </div>
        <Button
          type="submit"
          variant="secondary"
          size="sm"
          class="roomy:min-h-touch"
          data-testid="library-search-go"
        >
          {m.library_search_button()}
        </Button>
      </form>

      {#if canIngestIdentifier}
        <form class="flex min-w-0 flex-1 gap-2" onsubmit={submitIdentifier}>
          <input
            type="text"
            bind:value={identifierInput}
            placeholder={m.library_ingest_placeholder()}
            aria-label={m.library_ingest_placeholder()}
            data-testid="library-ingest-input"
            class="min-h-9 min-w-0 flex-1 rounded-md border border-input-border bg-background px-3 text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
          />
          <Button
            type="submit"
            variant="secondary"
            size="sm"
            disabled={store.busy}
            class="roomy:min-h-touch"
            data-testid="library-ingest-submit"
          >
            <PlusIcon class="size-4" />
            <span>{m.library_ingest_button()}</span>
          </Button>
        </form>
      {/if}
    </div>

    <div class="flex flex-wrap items-center gap-1.5" role="tablist" aria-label={m.library_title()}>
      {#each [['all', m.library_scope_all()], ['mine', m.library_scope_mine()], ['shared', m.library_scope_shared()]] as const as [tab, label] (tab)}
        <Button
          type="button"
          role="tab"
          aria-selected={store.scope === tab}
          variant={store.scope === tab ? 'default' : 'ghost'}
          size="sm"
          class="roomy:min-h-touch"
          data-testid="library-scope-{tab}"
          onclick={() => {
            switchScope(tab);
          }}
        >
          {label}
        </Button>
      {/each}
      {#if ingestNotice}
        <span class="ml-auto text-xs text-muted-foreground" role="status">{ingestNotice}</span>
      {/if}
    </div>

    {#if store.actionError && !store.selected}
      <p class="text-xs text-destructive" role="alert" data-testid="library-action-error">
        {store.actionError}
      </p>
    {/if}
  </header>

  <div class="library-body min-h-0 flex-1" data-detail-open={mobileDetailOpen ? 'true' : 'false'}>
    <div
      class="library-list-pane min-h-0 flex-col overflow-y-auto p-3"
      data-testid="library-list-pane"
    >
      {#if showingSearch}
        {#if store.searchStatus === 'loading'}
          {@render listSkeleton(3)}
        {:else if store.searchStatus === 'failed'}
          <p class="p-2 text-sm text-destructive" role="alert">{store.searchError}</p>
        {:else if store.hits.length === 0}
          <p class="p-2 text-sm text-muted-foreground">{m.library_search_empty()}</p>
        {:else}
          <ul class="flex flex-col gap-2" data-testid="library-search-hits">
            {#each store.hits as hit, idx (searchHitKey(hit, idx))}
              <li>
                <button
                  type="button"
                  data-testid="library-search-hit"
                  class="flex w-full flex-col gap-1 rounded-lg border bg-card p-3 text-left transition-colors hover:bg-muted roomy:min-h-touch"
                  onclick={(event: MouseEvent) => {
                    openDetailFrom(event.currentTarget);
                    void store.selectHit(hit);
                  }}
                >
                  <div class="flex items-center justify-between gap-2">
                    <span class="truncate text-sm font-medium text-foreground">{hit.title}</span>
                    {#if hit.pageNumber}
                      <span
                        class="shrink-0 rounded bg-muted px-1.5 py-0.5 text-xs text-muted-foreground"
                        data-testid="library-hit-page"
                      >
                        {pieceLabel(hit.pieceKind, hit.pageNumber)}
                      </span>
                    {/if}
                  </div>
                  <p class="text-xs text-muted-foreground" data-testid="library-hit-snippet">
                    {#each sliceHighlightedSnippet(hit.snippet, hit.highlights) as part (part.id)}
                      {#if part.highlighted}
                        <mark class="rounded bg-primary/15 px-0.5 text-foreground">
                          {part.text}
                        </mark>
                      {:else}
                        {part.text}
                      {/if}
                    {/each}
                  </p>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      {:else if store.listStatus === 'loading'}
        {@render listSkeleton(4)}
      {:else if store.listStatus === 'failed'}
        <p class="p-2 text-sm text-destructive" role="alert">{store.listError}</p>
      {:else if store.items.length === 0}
        <div
          class="flex flex-col items-center gap-2 rounded-lg border border-dashed px-4 py-10 text-center"
          data-testid="library-empty"
        >
          <p class="text-sm text-muted-foreground">{m.library_empty()}</p>
        </div>
      {:else}
        <ul class="flex flex-col gap-2" data-testid="library-items-list">
          {#each store.items as item (`${item.ownerId}:${item.libraryId}:${item.itemKey}`)}
            {@const current = isSelectedItem(item)}
            <li>
              <button
                type="button"
                data-testid="library-item-row"
                aria-current={current ? 'true' : undefined}
                class={[
                  'flex w-full flex-col gap-1 rounded-lg border p-3 text-left transition-colors hover:bg-muted roomy:min-h-touch',
                  current ? 'border-foreground bg-accent' : 'bg-card',
                ]}
                onclick={(event: MouseEvent) => {
                  openDetailFrom(event.currentTarget);
                  void store.selectItem(item);
                }}
              >
                <div class="flex items-center justify-between gap-2">
                  <span class="min-w-0 truncate text-sm font-medium text-foreground">
                    {item.title || item.fileName || item.citekey || item.itemKey}
                  </span>
                  <span class="flex shrink-0 items-center gap-1 text-xs text-muted-foreground">
                    {#if item.visibility === 'workspace'}
                      <GlobeIcon class="size-3.5" aria-hidden="true" />
                    {:else}
                      <LockIcon class="size-3.5" aria-hidden="true" />
                    {/if}
                    {#if item.pageCount > 0}
                      <span>{m.library_page_count({ count: String(item.pageCount) })}</span>
                    {/if}
                  </span>
                </div>
                <div class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                  {#if formatAuthors(item.authors)}
                    <span class="truncate">{formatAuthors(item.authors)}</span>
                  {/if}
                  {#if item.year}<span>{item.year}</span>{/if}
                  {#if statusLabel(item.ingestStatus)}
                    <span>{statusLabel(item.ingestStatus)}</span>
                  {/if}
                  {#if item.backlinkCount > 0}
                    <span>{m.library_cited_count({ count: String(item.backlinkCount) })}</span>
                  {/if}
                </div>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>

    <div
      bind:this={detailPane}
      tabindex="-1"
      class="library-detail-pane min-h-0 flex-col overflow-hidden outline-none"
    >
      <PaperDetailPanel
        {workspace}
        {store}
        {onOpenBacklink}
        onBack={mobileDetailOpen && !splitPane.current ? backToList : undefined}
      />
    </div>
  </div>
</div>

<BibliographyImportDialog bind:open={importOpen} {store} />
