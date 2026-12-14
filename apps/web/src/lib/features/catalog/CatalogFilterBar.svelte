<!--
  The filters of the catalog screen and the choice of its view (gallery, list,
  map). The words are taken a moment after the reader stops typing; the other
  filters at once. A year narrows the recap as well as the entries.
-->
<script lang="ts">
  import LayoutGridIcon from '@lucide/svelte/icons/layout-grid';
  import LayoutListIcon from '@lucide/svelte/icons/layout-list';
  import MapPinnedIcon from '@lucide/svelte/icons/map-pinned';
  import SearchIcon from '@lucide/svelte/icons/search';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Input } from '$lib/ui/input/index.js';

  import {
    filtering,
    NO_FILTERS,
    recentYears,
    starsNumber,
    type CatalogFilters,
    type CatalogView,
  } from './catalog.ts';

  interface Props {
    filters: CatalogFilters;
    view: CatalogView;
  }

  let { filters = $bindable(), view = $bindable() }: Props = $props();

  const uid = $props.id();
  const years = recentYears(new Date());
  const VIEWS = [
    { id: 'gallery', label: () => m.catalog_view_gallery(), icon: LayoutGridIcon },
    { id: 'list', label: () => m.catalog_view_list(), icon: LayoutListIcon },
    { id: 'map', label: () => m.catalog_view_map(), icon: MapPinnedIcon },
  ] as const;

  let words = $state(filters.q);
  let typing: ReturnType<typeof setTimeout> | undefined;

  function typed(): void {
    clearTimeout(typing);
    typing = setTimeout(() => {
      filters.q = words;
    }, 250);
  }

  function clear(): void {
    clearTimeout(typing);
    words = '';
    filters = { ...NO_FILTERS };
  }

  $effect(() => () => {
    clearTimeout(typing);
  });
</script>

<div class="bar" data-testid="catalog-filters">
  <label class="search">
    <span class="sr-only">{m.catalog_search()}</span>
    <SearchIcon aria-hidden="true" />
    <Input
      type="search"
      class="roomy:h-touch"
      data-testid="catalog-search"
      placeholder={m.catalog_search_placeholder()}
      bind:value={words}
      oninput={typed}
    />
  </label>
  <label class="pick">
    <span class="sr-only">{m.catalog_min_rating()}</span>
    <select class="select" data-testid="catalog-min-rating" bind:value={filters.minRatingHalf}>
      <option value={0}>{m.catalog_any_rating()}</option>
      {#each [10, 9, 8, 7, 6, 5, 4, 3, 2] as half (half)}
        <option value={half}>{m.catalog_rating_at_least({ stars: starsNumber(half) })}</option>
      {/each}
    </select>
  </label>
  <label class="pick">
    <span class="sr-only">{m.catalog_year()}</span>
    <select class="select" data-testid="catalog-year" bind:value={filters.year}>
      <option value={0}>{m.catalog_any_year()}</option>
      {#each years as year (year)}
        <option value={year}>{year}</option>
      {/each}
    </select>
  </label>
  <label class="tag" for={`${uid}-tag`}>
    <span class="sr-only">{m.catalog_tag()}</span>
    <Input
      id={`${uid}-tag`}
      class="roomy:h-touch"
      data-testid="catalog-tag"
      placeholder={m.catalog_tag_placeholder()}
      bind:value={filters.tag}
    />
  </label>
  <label class="placed">
    <input type="checkbox" data-testid="catalog-placed" bind:checked={filters.placedOnly} />
    {m.catalog_placed_only()}
  </label>
  {#if filtering(filters)}
    <button type="button" class="clear" data-testid="catalog-clear" onclick={clear}>
      {m.catalog_clear_filters()}
    </button>
  {/if}
  <div class="views" role="group" aria-label={m.catalog_views()}>
    {#each VIEWS as one (one.id)}
      <button
        type="button"
        aria-pressed={view === one.id}
        data-testid={`catalog-view-${one.id}`}
        onclick={() => (view = one.id)}
      >
        <one.icon aria-hidden="true" />
        <span>{one.label()}</span>
      </button>
    {/each}
  </div>
</div>

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
  }
  .search {
    position: relative;
    flex: 1 1 14rem;
    min-width: 0;
  }
  .search :global(svg) {
    position: absolute;
    inset-inline-start: 0.625rem;
    top: 50%;
    width: 1rem;
    height: 1rem;
    color: var(--muted-foreground);
    transform: translateY(-50%);
    pointer-events: none;
  }
  .search :global(input) {
    padding-inline-start: 2rem;
  }
  .pick,
  .tag {
    flex: 0 1 9.5rem;
    min-width: 0;
  }
  .select {
    width: 100%;
    height: 2.25rem;
    padding-inline: 0.5rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius-lg);
    background: transparent;
    color: var(--foreground);
    font-size: var(--text-base);
  }
  @media (pointer: fine) and (min-width: 48rem) {
    .select {
      font-size: var(--text-sm);
    }
  }
  .select:focus-visible,
  .views button:focus-visible,
  .clear:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .placed {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    font-size: 0.875rem;
    white-space: nowrap;
  }
  .clear {
    border: 0;
    background: none;
    color: var(--muted-foreground);
    font-size: 0.875rem;
    text-decoration: underline;
    cursor: pointer;
  }
  .views {
    display: inline-flex;
    margin-inline-start: auto;
    padding: 0.125rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
  }
  .views button {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    min-height: 2rem;
    padding: 0 0.625rem;
    border: 0;
    border-radius: var(--radius-md);
    background: none;
    color: var(--muted-foreground);
    font-size: 0.875rem;
    font-weight: 500;
    cursor: pointer;
  }
  .views button[aria-pressed='true'] {
    background: var(--accent);
    color: var(--foreground);
  }
  .views :global(svg) {
    width: 1rem;
    height: 1rem;
  }
  /* Comfortable density / coarse pointer touch targets (`>= 44px`). */
  :global([data-density='comfortable']) .bar :is(.select, .placed, .clear, .views button) {
    min-height: 2.75rem;
  }
  :global([data-density='comfortable']) .select {
    height: 2.75rem;
  }
  @media (pointer: coarse) {
    :global(html:not([data-density])) .bar :is(.select, .placed, .clear, .views button) {
      min-height: 2.75rem;
    }
    :global(html:not([data-density])) .select {
      height: 2.75rem;
    }
  }
  /* A phone: the filters two by two under the search, the views across the width (`>= 44px` touch). */
  @media (max-width: 40rem) {
    .pick,
    .tag {
      flex: 1 1 40%;
    }
    .search :global(input),
    .tag :global(input),
    .select {
      height: 2.75rem;
      min-height: 2.75rem;
    }
    .placed,
    .clear {
      min-height: 2.75rem;
    }
    .views {
      flex: 1 1 100%;
      margin-inline-start: 0;
    }
    .views button {
      flex: 1;
      justify-content: center;
      min-height: 2.75rem;
    }
  }
</style>
