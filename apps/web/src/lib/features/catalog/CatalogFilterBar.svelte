<!--
  The filters of the catalog screen and the choice of its view (gallery, list,
  map), with their order where they are listed. The words are taken a moment
  after the reader stops typing; the other filters at once, some of them by one
  press: the best rated, those with a place, and the tags most of the entries
  have. A year narrows the recap as well as the entries.
-->
<script lang="ts">
  import LayoutGridIcon from '@lucide/svelte/icons/layout-grid';
  import LayoutListIcon from '@lucide/svelte/icons/layout-list';
  import MapPinnedIcon from '@lucide/svelte/icons/map-pinned';
  import SearchIcon from '@lucide/svelte/icons/search';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Input } from '$lib/ui/input/index.js';

  import {
    CATALOG_SORTS,
    filtering,
    NO_FILTERS,
    recentYears,
    starsNumber,
    tagOf,
    TOP_RATED_HALF,
    type CatalogFilters,
    type CatalogSort,
    type CatalogView,
    type TagCount,
  } from './catalog.ts';

  interface Props {
    filters: CatalogFilters;
    sort: CatalogSort;
    view: CatalogView;
    /** The tags to narrow by with one press, the most used first. */
    topTags?: readonly TagCount[];
  }

  let {
    filters = $bindable(),
    sort = $bindable(),
    view = $bindable(),
    topTags = [],
  }: Props = $props();

  const uid = $props.id();
  const years = recentYears(new Date());
  const VIEWS = [
    { id: 'gallery', label: () => m.catalog_view_gallery(), icon: LayoutGridIcon },
    { id: 'list', label: () => m.catalog_view_list(), icon: LayoutListIcon },
    { id: 'map', label: () => m.catalog_view_map(), icon: MapPinnedIcon },
  ] as const;

  const SORT_NAMES: Readonly<Record<CatalogSort, () => string>> = {
    newest: () => m.catalog_sort_newest(),
    rating: () => m.catalog_sort_rating(),
    visited: () => m.catalog_sort_visited(),
    name: () => m.catalog_sort_name(),
  };

  /** What is typed; the words searched for once they are set, here or by the recap. */
  let words = $derived(filters.q);
  const chosenTag = $derived(tagOf(filters));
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
      {#each [10, 9, 8, 7, 6, 5, 4, 3, 2, 1] as half (half)}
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
  {#if view !== 'map'}
    <label class="pick">
      <span class="sr-only">{m.catalog_sort()}</span>
      <select class="select" data-testid="catalog-sort" bind:value={sort}>
        {#each CATALOG_SORTS as one (one)}
          <option value={one}>{SORT_NAMES[one]()}</option>
        {/each}
      </select>
    </label>
  {/if}
  <label class="chip">
    <input
      type="checkbox"
      data-testid="catalog-top-rated"
      bind:checked={
        () => filters.minRatingHalf === TOP_RATED_HALF,
        (on) => (filters.minRatingHalf = on ? TOP_RATED_HALF : 0)
      }
    />
    {m.catalog_top_rated({ stars: starsNumber(TOP_RATED_HALF) })}
  </label>
  <label class="chip">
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
  {#if topTags.length > 0}
    <div
      class="tags"
      role="group"
      aria-label={m.catalog_top_tags()}
      title={m.catalog_top_tags()}
      data-testid="catalog-top-tags"
    >
      {#each topTags as { tag } (tag)}
        <button
          type="button"
          class="chip"
          data-testid="catalog-tag-chip"
          aria-pressed={chosenTag === tag}
          onclick={() => (filters.tag = chosenTag === tag ? '' : tag)}
        >
          <span class="word">#{tag}</span>
        </button>
      {/each}
    </div>
  {/if}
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
  .chip:has(:focus-visible),
  .chip:focus-visible,
  .views button:focus-visible,
  .clear:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    min-height: 2.25rem;
    padding: 0 0.75rem;
    border: 1px solid var(--border);
    border-radius: 999px;
    font-size: 0.875rem;
    white-space: nowrap;
    cursor: pointer;
  }
  .chip input {
    accent-color: var(--primary);
  }
  .chip:has(:checked),
  .chip[aria-pressed='true'] {
    border-color: var(--primary);
    background: var(--accent);
  }
  .tags {
    display: flex;
    flex: 1 1 100%;
    flex-wrap: wrap;
    gap: 0.375rem;
    min-width: 0;
  }
  .tags .chip {
    min-height: 2rem;
    max-width: 100%;
  }
  .word {
    overflow: hidden;
    text-overflow: ellipsis;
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
  :global([data-density='comfortable']) .bar :is(.select, .chip, .clear, .views button) {
    min-height: 2.75rem;
  }
  :global([data-density='comfortable']) .select {
    height: 2.75rem;
  }
  @media (pointer: coarse) {
    :global(html:not([data-density])) .bar :is(.select, .chip, .clear, .views button) {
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
    .chip,
    .tags .chip,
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
