<!--
  The entries the filters ask for, as the view chosen: a gallery of their
  photos, a list, or the map of every place (`CatalogMap.svelte`, fetched with
  the vector map only when it is first shown). A page at a time: "Load more"
  asks for the next.
-->
<script lang="ts" module>
  import type CatalogMapView from './CatalogMap.svelte';

  /** The map and its engine: fetched once when first shown; cleared on failure so retry works. */
  let mapChunk: Promise<{ default: typeof CatalogMapView }> | undefined;
  const loadMap = () =>
    (mapChunk ??= import('./CatalogMap.svelte').catch((error: unknown) => {
      mapChunk = undefined;
      throw error;
    }));
</script>

<script lang="ts">
  import BookOpenIcon from '@lucide/svelte/icons/book-open';
  import CoffeeIcon from '@lucide/svelte/icons/coffee';
  import FilmIcon from '@lucide/svelte/icons/film';
  import ImageIcon from '@lucide/svelte/icons/image';
  import StarIcon from '@lucide/svelte/icons/star';
  import UtensilsIcon from '@lucide/svelte/icons/utensils';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CatalogCategory, CatalogEntry } from '$lib/state/catalog-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { CatalogHub } from './catalog-hub.svelte.ts';
  import {
    filtering,
    starsNumber,
    starsText,
    type CatalogFilters,
    type CatalogView,
  } from './catalog.ts';

  interface Props {
    hub: CatalogHub;
    workspace: Workspace;
    view: CatalogView;
    filters: CatalogFilters;
    onOpen: (entry: CatalogEntry) => void;
    onAdd: () => void;
    onRetry: () => void;
  }

  let { hub, workspace, view, filters, onOpen, onAdd, onRetry }: Props = $props();

  let mapAttempt = $state(0);
  const mapPromise = $derived(
    view === 'map' && hub.entriesStatus !== 'failed' && mapAttempt >= 0 ? loadMap() : undefined,
  );

  const coverOf = (entry: CatalogEntry) => hub.api.coverUrl(hub.workspaceId, entry);
  const catalogName = (entry: CatalogEntry) => hub.catalogOf(entry.catalogId)?.title ?? '';
  const CATEGORY_FALLBACK_ICON: Record<CatalogCategory, typeof StarIcon> = {
    dining: UtensilsIcon,
    cafe_drink: CoffeeIcon,
    book: BookOpenIcon,
    film: FilmIcon,
    exhibition: ImageIcon,
    other: StarIcon,
  };
</script>

{#snippet rating(entry: CatalogEntry)}
  {#if entry.ratingHalf !== null}
    <span
      class="stars"
      aria-label={m.catalog_rating_label({ stars: starsNumber(entry.ratingHalf) })}
    >
      {starsText(entry.ratingHalf)}
    </span>
  {/if}
{/snippet}

{#if hub.entriesStatus === 'failed'}
  <div class="note" role="alert">
    <p>{m.app_problem_load()}</p>
    <Button variant="outline" onclick={onRetry}>{m.app_retry()}</Button>
  </div>
{:else if view === 'map' && mapPromise}
  {#await mapPromise}
    <p class="note" aria-busy="true">{m.catalog_loading()}</p>
  {:then module}
    <module.default {workspace} entries={hub.entries} {catalogName} {onOpen} />
  {:catch}
    <div class="note" role="alert">
      <p>{m.app_problem_load()}</p>
      <Button
        variant="outline"
        onclick={() => {
          mapAttempt += 1;
        }}
      >
        {m.app_retry()}
      </Button>
    </div>
  {/await}
{:else if hub.entriesStatus === 'loading' && hub.entries.length === 0}
  {#if view === 'gallery'}
    <div class="gallery" role="status" aria-busy="true" data-testid="catalog-entries-skeleton">
      <span class="sr-only">{m.catalog_loading()}</span>
      {#each [0, 1, 2, 3] as slot (slot)}
        <div class="card animate-pulse" aria-hidden="true">
          <span class="photo"></span>
          <span class="text">
            <span class="h-4 w-24 rounded bg-muted"></span>
            <span class="mt-1 h-4 w-36 rounded bg-muted/60"></span>
          </span>
        </div>
      {/each}
    </div>
  {:else}
    <div role="status" aria-busy="true" data-testid="catalog-entries-skeleton">
      <span class="sr-only">{m.catalog_loading()}</span>
      <ul class="list" aria-hidden="true">
        {#each [0, 1, 2, 3] as slot (slot)}
          <li>
            <div class="row animate-pulse">
              <span class="h-4 w-36 rounded bg-muted"></span>
              <span class="h-4 w-16 rounded bg-muted/60"></span>
              <span class="h-4 w-full rounded bg-muted/60"></span>
            </div>
          </li>
        {/each}
      </ul>
    </div>
  {/if}
{:else if hub.entriesStatus === 'ready' && hub.entries.length === 0}
  <div class="none" data-testid="catalog-empty">
    {#if filtering(filters)}
      <p>{m.catalog_empty_filtered()}</p>
    {:else}
      <p>{m.catalog_empty()}</p>
      <Button variant="outline" onclick={onAdd}>{m.catalog_add_entry()}</Button>
    {/if}
  </div>
{:else if view === 'gallery'}
  <ul class="gallery" data-testid="catalog-gallery" aria-busy={hub.entriesStatus === 'loading'}>
    {#each hub.entries as entry (entry.id)}
      {@const cover = coverOf(entry)}
      {@const catalog = hub.catalogOf(entry.catalogId)}
      {@const FallbackIcon = CATEGORY_FALLBACK_ICON[catalog?.category ?? 'other']}
      <li>
        <button
          type="button"
          class="card"
          data-testid="catalog-card"
          onclick={() => {
            onOpen(entry);
          }}
        >
          <span class="photo">
            {#if cover}
              <img src={cover} alt="" loading="lazy" decoding="async" />
            {:else}
              <span class="placeholder" aria-hidden="true">
                {#if catalog?.icon}
                  {catalog.icon}
                {:else}
                  <FallbackIcon class="size-9 text-muted-foreground" />
                {/if}
              </span>
            {/if}
          </span>
          <span class="text">
            <span class="title">{entry.title}</span>
            {@render rating(entry)}
            {#if entry.oneLiner}<span class="line">{entry.oneLiner}</span>{/if}
            <span class="meta">
              {[entry.experiencedOn, entry.placeName || entry.region].filter(Boolean).join(' · ')}
            </span>
          </span>
        </button>
      </li>
    {/each}
  </ul>
{:else}
  <ul class="list" data-testid="catalog-list" aria-busy={hub.entriesStatus === 'loading'}>
    {#each hub.entries as entry (entry.id)}
      <li>
        <button
          type="button"
          class="row"
          data-testid="catalog-row"
          onclick={() => {
            onOpen(entry);
          }}
        >
          <span class="row-title">
            <span class="title">{entry.title}</span>
            {#if entry.subtitle}<span class="sub">{entry.subtitle}</span>{/if}
          </span>
          <span class="row-rating">{@render rating(entry)}</span>
          <span class="row-line">{entry.oneLiner}</span>
          <span class="row-place">{entry.placeName || entry.region}</span>
          <span class="row-day">{entry.experiencedOn}</span>
          <span class="row-tags">{entry.tags.map((tag) => `#${tag}`).join(' ')}</span>
        </button>
      </li>
    {/each}
  </ul>
{/if}

{#if view !== 'map' && hub.next !== null && hub.entriesStatus === 'ready'}
  <div class="more">
    <Button
      variant="outline"
      data-testid="catalog-more"
      disabled={hub.loadingMore}
      onclick={() => void hub.loadMore()}
    >
      {m.catalog_load_more()}
    </Button>
    {#if hub.moreFailed}
      <p role="alert" data-testid="catalog-more-failed">
        {m.catalog_load_more_failed()}
      </p>
    {/if}
  </div>
{/if}

<style>
  .gallery,
  .list {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .gallery {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 11rem), 1fr));
    gap: 0.75rem;
  }
  @media (min-width: 90rem) {
    .gallery {
      grid-template-columns: repeat(auto-fill, minmax(13rem, 1fr));
      gap: 1rem;
    }
  }
  @media (min-width: 120rem) {
    .gallery {
      grid-template-columns: repeat(auto-fill, minmax(14.5rem, 1fr));
    }
  }
  .card {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    padding: 0;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: calc(var(--radius) * 1.4);
    background: var(--card);
    color: var(--card-foreground);
    text-align: start;
    cursor: pointer;
  }
  .card:hover {
    border-color: var(--ring);
  }
  .card:focus-visible,
  .row:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .photo {
    display: block;
    aspect-ratio: 4 / 3;
    background: var(--muted);
  }
  .photo img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .placeholder {
    display: grid;
    place-items: center;
    height: 100%;
    font-size: 2.25rem;
  }
  .text {
    display: flex;
    flex-direction: column;
    gap: 0.125rem;
    padding: 0.625rem 0.75rem 0.75rem;
    min-width: 0;
  }
  .title {
    overflow: hidden;
    font-weight: 500;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .stars {
    color: var(--option-orange);
    font-size: 0.875rem;
    letter-spacing: 0.05em;
  }
  .line {
    display: -webkit-box;
    overflow: hidden;
    font-size: 0.875rem;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }
  .meta,
  .sub {
    overflow: hidden;
    color: var(--muted-foreground);
    font-size: 0.75rem;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .list {
    border: 1px solid var(--border);
    border-radius: calc(var(--radius) * 1.4);
    overflow: hidden;
  }
  .list li + li {
    border-top: 1px solid var(--border);
  }
  .row {
    display: grid;
    grid-template-columns: minmax(10rem, 2fr) 6rem minmax(0, 3fr) minmax(0, 1.5fr) 6.5rem minmax(
        0,
        1fr
      );
    gap: 0.75rem;
    align-items: center;
    width: 100%;
    min-height: 3rem;
    padding: 0.5rem 0.875rem;
    border: 0;
    background: var(--background);
    color: var(--foreground);
    font-size: 0.875rem;
    text-align: start;
    cursor: pointer;
  }
  .row:hover {
    background: var(--accent);
  }
  .row > span {
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .row-title {
    display: flex;
    flex-direction: column;
  }
  .row-line,
  .row-place,
  .row-day,
  .row-tags {
    color: var(--muted-foreground);
  }
  /* Narrower: the title, the stars and the review; a phone: those stacked. */
  @media (max-width: 64rem) {
    .row {
      grid-template-columns: minmax(0, 2fr) 6rem minmax(0, 3fr);
    }
    .row-place,
    .row-day,
    .row-tags {
      display: none;
    }
  }
  @media (max-width: 40rem) {
    .row {
      grid-template-columns: minmax(0, 1fr) auto;
    }
    .row-line {
      grid-column: 1 / -1;
    }
  }
  .more,
  .none,
  .note {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.5rem;
    padding: 1rem;
    color: var(--muted-foreground);
    text-align: center;
  }
  .none {
    padding-block: 3rem;
    border: 1px dashed var(--border);
    border-radius: calc(var(--radius) * 1.4);
  }
  .none p,
  .note p {
    margin: 0;
  }
</style>
