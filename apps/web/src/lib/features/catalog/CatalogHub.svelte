<!--
  The taste and place catalogs of a workspace (`/w/{workspaceId}/catalog`): the
  shelf of catalogs, the filters, the recap of the year, and the entries as a
  gallery of photos, a list, or a map of every place (`CatalogMap.svelte`, which
  brings the vector map with it, fetched only when the map is opened). "Add
  entry" and an entry opened go to a drawer (`EntryDrawer.svelte`).

  Every reading is given up when another is asked for (`catalog-hub.svelte.ts`):
  what is shown is what the filters shown ask for.
-->
<script lang="ts">
  import PlusIcon from '@lucide/svelte/icons/plus';
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Catalog, CatalogEntry, CatalogsApi } from '$lib/state/catalog-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { CatalogHub } from './catalog-hub.svelte.ts';
  import {
    NO_FILTERS,
    queryOf,
    SERVER_SORT,
    type CatalogFilters,
    type CatalogSort,
    type CatalogView,
  } from './catalog.ts';
  import CatalogDrawer from './CatalogDrawer.svelte';
  import CatalogEntries from './CatalogEntries.svelte';
  import CatalogFilterBar from './CatalogFilterBar.svelte';
  import CatalogImport from './CatalogImport.svelte';
  import CatalogShelf from './CatalogShelf.svelte';
  import EntryDrawer from './EntryDrawer.svelte';
  import RecapCard from './RecapCard.svelte';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
  }

  let { workspace, workspaceId }: Props = $props();

  let hub = $state.raw<CatalogHub | undefined>();
  let unavailable = $state(false);
  let selected = $state<string | undefined>(undefined);
  let view = $state<CatalogView>('gallery');
  let filters = $state<CatalogFilters>({ ...NO_FILTERS });
  let sort = $state<CatalogSort>(SERVER_SORT);

  let entryOpen = $state(false);
  let editing = $state.raw<CatalogEntry | undefined>(undefined);
  let catalogOpen = $state(false);
  let importOpen = $state(false);
  let catalogEditing = $state.raw<Catalog | undefined>(undefined);
  let opener: HTMLElement | null = null;

  const query = $derived(queryOf(selected, filters, view));
  const recapYear = $derived(filters.year > 0 ? filters.year : undefined);
  const selectedCatalog = $derived(selected ? hub?.catalogOf(selected) : undefined);

  // The API comes with its own chunk; the screen of another workspace is another hub.
  $effect(() => {
    const open = workspace.backend.catalogs;
    const id = workspaceId;
    if (!open) {
      unavailable = true;
      return;
    }
    let live = true;
    let made: CatalogHub | undefined;
    open().then(
      (api: CatalogsApi) => {
        if (!live) return;
        made = new CatalogHub(api, id);
        hub = made;
        void made.loadCatalogs();
      },
      () => {
        if (live) unavailable = true;
      },
    );
    return () => {
      live = false;
      made?.stop();
    };
  });

  $effect(() => {
    const asked = query;
    const current = hub;
    if (current) untrack(() => void current.loadEntries(asked));
  });

  $effect(() => {
    const catalogId = selected;
    const year = recapYear;
    const current = hub;
    if (current) untrack(() => void current.loadRecap(catalogId, year));
  });

  function remember(): void {
    opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  }

  function addEntry(): void {
    remember();
    editing = undefined;
    entryOpen = true;
  }

  function openEntry(entry: CatalogEntry): void {
    remember();
    editing = entry;
    entryOpen = true;
  }

  function newCatalog(): void {
    remember();
    catalogEditing = undefined;
    catalogOpen = true;
  }

  function editCatalog(catalog: Catalog): void {
    remember();
    catalogEditing = catalog;
    catalogOpen = true;
  }

  /** An entry was recorded, changed or deleted: counts, entries and recap follow. */
  function entriesChanged(): void {
    if (!hub) return;
    void hub.loadCatalogs();
    void hub.loadEntries(query);
    void hub.loadRecap(selected, recapYear);
  }

  function catalogSaved(catalog: Catalog): void {
    if (!hub) return;
    void hub.loadCatalogs();
    selected = catalog.id;
  }

  function importPlaces(): void {
    remember();
    importOpen = true;
  }

  /** Places went into a catalog: it, its counts, the entries and the recap follow. */
  function placesImported(catalogId: string): void {
    if (!hub) return;
    void hub.loadCatalogs();
    if (selected === catalogId || selected === undefined) {
      void hub.loadEntries(query);
      void hub.loadRecap(selected, recapYear);
    }
  }

  function catalogDeleted(): void {
    const wasAll = selected === undefined;
    selected = undefined;
    if (!hub) return;
    void hub.loadCatalogs();
    if (wasAll) {
      void hub.loadEntries(query);
      void hub.loadRecap(undefined, recapYear);
    }
  }
</script>

<section class="hub" data-testid="catalog-page" aria-labelledby="catalog-heading">
  <header class="head">
    <div class="titles">
      <h1 id="catalog-heading">{m.catalog_title()}</h1>
      <p class="lede">{m.catalog_lede()}</p>
    </div>
    <div class="actions">
      {#if hub}
        <Button variant="outline" data-testid="catalog-import-open" onclick={importPlaces}>
          {m.catalog_import_open()}
        </Button>
      {/if}
      {#if hub && hub.catalogs.length > 0}
        <Button data-testid="catalog-add-entry" onclick={addEntry}>
          <PlusIcon aria-hidden="true" />
          {m.catalog_add_entry()}
        </Button>
      {/if}
    </div>
  </header>

  {#if unavailable}
    <p role="alert" class="notice">{m.app_problem_load()}</p>
  {:else if !hub}
    <div class="grid gap-3" role="status" aria-busy="true" data-testid="catalog-skeleton">
      <span class="sr-only">{m.catalog_loading()}</span>
      <div class="h-9 w-48 animate-pulse rounded-full bg-muted" aria-hidden="true"></div>
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2" aria-hidden="true">
        <div class="h-12 animate-pulse rounded-xl border bg-muted/40"></div>
        <div class="h-12 animate-pulse rounded-xl border bg-muted/40"></div>
      </div>
    </div>
  {:else}
    <CatalogShelf
      catalogs={hub.catalogs}
      status={hub.catalogsStatus}
      bind:selected
      onNew={newCatalog}
      onEdit={editCatalog}
      onRetry={() => void hub?.loadCatalogs()}
    />
    {#if hub.catalogs.length > 0}
      <CatalogFilterBar bind:filters bind:sort bind:view topTags={hub.topTags} />
      <RecapCard
        recap={hub.recap}
        status={hub.recapStatus}
        year={recapYear}
        catalog={selectedCatalog}
        coverUrl={(entry: CatalogEntry) => hub?.api.coverUrl(workspaceId, entry)}
        onOpen={openEntry}
        bind:filters
      />
      <CatalogEntries
        {hub}
        {workspace}
        {view}
        {filters}
        {sort}
        title={selectedCatalog?.title ?? m.catalog_title()}
        onOpen={openEntry}
        onAdd={addEntry}
        onRetry={() => void hub?.loadEntries(query)}
      />
    {/if}
    <EntryDrawer
      bind:open={entryOpen}
      {hub}
      {workspace}
      entry={editing}
      catalogId={selected ?? hub.catalogs[0]?.id ?? ''}
      returnFocus={() => opener}
      onChanged={entriesChanged}
    />
    <CatalogImport
      bind:open={importOpen}
      {hub}
      {selected}
      returnFocus={() => opener}
      onImported={placesImported}
    />
    <CatalogDrawer
      bind:open={catalogOpen}
      {hub}
      {workspace}
      catalog={catalogEditing}
      returnFocus={() => opener}
      onSaved={catalogSaved}
      onDeleted={catalogDeleted}
    />
  {/if}
</section>

<style>
  .hub {
    display: flex;
    flex-direction: column;
    gap: 1rem;
    box-sizing: border-box;
    width: 100%;
    max-width: 120rem;
    margin-inline: auto;
    padding: 1.25rem clamp(0.75rem, 3vw, 2.5rem) 3rem;
    min-width: 0;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 0.75rem;
    padding-bottom: 0.75rem;
    border-bottom: 1px solid var(--border);
  }

  .titles {
    min-width: 0;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  h1 {
    margin: 0;
    font-size: clamp(1.375rem, 2vw, 1.75rem);
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  .lede {
    margin: 0.25rem 0 0;
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }

  .notice {
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }
</style>
