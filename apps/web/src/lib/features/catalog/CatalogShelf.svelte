<!--
  The shelf of the workspace's catalogs: "All", then each catalog with its icon
  and how many entries it has; choosing one narrows the screen to it. The one
  chosen can be changed (its pencil), and "New catalog" makes one. With none,
  the shelf invites the first.
-->
<script lang="ts">
  import BookOpenIcon from '@lucide/svelte/icons/book-open';
  import LayoutGridIcon from '@lucide/svelte/icons/layout-grid';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import PlusIcon from '@lucide/svelte/icons/plus';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Catalog } from '$lib/state/catalog-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { Loading } from './catalog-hub.svelte.ts';
  import CatalogCategoryIcon from './CatalogCategoryIcon.svelte';

  interface Props {
    catalogs: readonly Catalog[];
    status: Loading;
    selected: string | undefined;
    onNew: () => void;
    onEdit: (catalog: Catalog) => void;
    onRetry: () => void;
  }

  let { catalogs, status, selected = $bindable(), onNew, onEdit, onRetry }: Props = $props();

  const total = $derived(catalogs.reduce((sum, catalog) => sum + catalog.entryCount, 0));
  const chosen = $derived(catalogs.find((catalog) => catalog.id === selected));
</script>

{#if status === 'failed' && catalogs.length === 0}
  <div class="empty" role="alert">
    <p>{m.app_problem_load()}</p>
    <Button variant="outline" onclick={onRetry}>{m.app_retry()}</Button>
  </div>
{:else if status === 'ready' && catalogs.length === 0}
  <div class="empty first" data-testid="catalog-first">
    <span class="big" aria-hidden="true"><BookOpenIcon /></span>
    <p class="title">{m.catalog_first_title()}</p>
    <p>{m.catalog_first_body()}</p>
    <Button data-testid="catalog-new" onclick={onNew}>
      <PlusIcon aria-hidden="true" />
      {m.catalog_new()}
    </Button>
  </div>
{:else}
  <div class="shelf" role="toolbar" aria-label={m.catalog_shelf()} data-testid="catalog-shelf">
    <button
      type="button"
      class="chip"
      aria-pressed={selected === undefined}
      data-testid="catalog-chip-all"
      onclick={() => (selected = undefined)}
    >
      <LayoutGridIcon aria-hidden="true" />
      <span class="name">{m.catalog_all()}</span>
      <span class="count">{total}</span>
    </button>
    {#each catalogs as catalog (catalog.id)}
      <button
        type="button"
        class="chip"
        aria-pressed={selected === catalog.id}
        data-testid="catalog-chip"
        onclick={() => (selected = catalog.id)}
      >
        <CatalogCategoryIcon category={catalog.category} icon={catalog.icon} />
        <span class="name">{catalog.title}</span>
        <span class="count">{catalog.entryCount}</span>
      </button>
    {/each}
    {#if chosen}
      <button
        type="button"
        class="chip quiet"
        data-testid="catalog-edit"
        aria-label={m.catalog_edit_named({ title: chosen.title })}
        onclick={() => {
          onEdit(chosen);
        }}
      >
        <PencilIcon aria-hidden="true" />
      </button>
    {/if}
    <button type="button" class="chip quiet" data-testid="catalog-new" onclick={onNew}>
      <PlusIcon aria-hidden="true" />
      <span class="name">{m.catalog_new()}</span>
    </button>
  </div>
{/if}

<style>
  .shelf {
    display: flex;
    gap: 0.5rem;
    overflow-x: auto;
    padding-block: 0.125rem;
    scrollbar-width: thin;
    overscroll-behavior-x: contain;
  }
  .chip {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 0.375rem;
    min-height: 2.25rem;
    max-width: 16rem;
    padding: 0 0.75rem;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--background);
    color: var(--foreground);
    font-size: 0.875rem;
    cursor: pointer;
  }
  .chip:hover {
    background: var(--accent);
  }
  .chip:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .chip[aria-pressed='true'] {
    border-color: var(--primary);
    background: var(--primary);
    color: var(--primary-foreground);
  }
  .chip.quiet {
    color: var(--muted-foreground);
  }
  .chip :global(svg) {
    width: 1rem;
    height: 1rem;
  }
  .name {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .count {
    font-variant-numeric: tabular-nums;
    opacity: 0.7;
  }
  @media (pointer: coarse) {
    .chip {
      min-height: 2.75rem;
    }
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.5rem;
    padding: 2.5rem 1rem;
    border: 1px dashed var(--border);
    border-radius: calc(var(--radius) * 1.4);
    color: var(--muted-foreground);
    text-align: center;
  }
  .empty p {
    margin: 0;
  }
  .big {
    display: grid;
    place-items: center;
    color: var(--muted-foreground);
  }
  .big :global(svg) {
    width: 2.5rem;
    height: 2.5rem;
  }
  .title {
    color: var(--foreground);
    font-weight: 600;
  }
</style>
