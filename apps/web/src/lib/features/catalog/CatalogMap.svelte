<!--
  The taste map: every place the filters keep, on the self-hosted vector map
  (`VectorMap`, its engine fetched with this file), beside the list of the
  places. A pin or a place chosen shows its entry with links to it in Google
  Maps and Apple Maps, which the reader follows: nothing here asks a map
  service. Without WebGL or a basemap, the list alone is shown.
-->
<script lang="ts">
  import ExternalLinkIcon from '@lucide/svelte/icons/external-link';

  import VectorMap from '$lib/components/vector-map/VectorMap.svelte';
  import type { VectorBasemapConfig, VectorMapPin } from '$lib/components/vector-map/types.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CatalogEntry } from '$lib/state/catalog-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { appleMapsUrl, googleMapsUrl, placed, starsNumber, starsText } from './catalog.ts';

  interface Props {
    workspace: Workspace;
    entries: readonly CatalogEntry[];
    catalogName: (entry: CatalogEntry) => string;
    onOpen: (entry: CatalogEntry) => void;
  }

  let { workspace, entries, catalogName, onOpen }: Props = $props();

  let basemap = $state<VectorBasemapConfig>({ basePath: '', available: false });
  let vectorFailed = $state(false);
  let chosenId = $state<string | undefined>(undefined);

  $effect(() => {
    const source = workspace.backend;
    if (!source.mapBasemap) return;
    let live = true;
    source.mapBasemap().then(
      (resolved) => {
        if (live) basemap = resolved;
      },
      () => {
        if (live) basemap = { basePath: '', available: false };
      },
    );
    return () => {
      live = false;
    };
  });

  const places = $derived(entries.filter(placed));
  const chosen = $derived(places.find((entry) => entry.id === chosenId));
  const pins = $derived<VectorMapPin[]>(
    places.map((entry) => ({
      id: entry.id,
      lat: entry.lat,
      lng: entry.lng,
      label: entry.placeName ? `${entry.title} · ${entry.placeName}` : entry.title,
      badge: entry.ratingHalf === null ? undefined : starsNumber(entry.ratingHalf),
      kind: 'card',
      selected: entry.id === chosenId,
    })),
  );
  const fitKey = $derived(places.map((entry) => entry.id).join('|'));
</script>

<div class="taste-map" data-testid="catalog-map">
  <div class="stage">
    {#if basemap.available && !vectorFailed}
      <VectorMap
        {basemap}
        {pins}
        {fitKey}
        ariaLabel={m.catalog_map_label()}
        emptyMessage={m.catalog_map_empty()}
        pinTestIdPrefix="catalog-map"
        onSelectPin={(id: string) => (chosenId = id)}
        onUnavailable={() => (vectorFailed = true)}
      />
    {:else}
      <p class="fallback" data-testid="catalog-map-fallback">
        {places.length === 0 ? m.catalog_map_empty() : m.catalog_map_unavailable()}
      </p>
    {/if}
  </div>

  <aside class="side" aria-label={m.catalog_map_places()}>
    {#if chosen}
      <section class="chosen" data-testid="catalog-map-chosen" aria-live="polite">
        <p class="kicker">{catalogName(chosen)}</p>
        <h2>{chosen.title}</h2>
        {#if chosen.ratingHalf !== null}
          <p
            class="stars"
            aria-label={m.catalog_rating_label({ stars: starsNumber(chosen.ratingHalf) })}
          >
            {starsText(chosen.ratingHalf)}
          </p>
        {/if}
        {#if chosen.oneLiner}<p class="line">{chosen.oneLiner}</p>{/if}
        {#if chosen.placeName || chosen.formattedAddress}
          <p class="where">{chosen.placeName || chosen.formattedAddress}</p>
        {/if}
        <div class="links">
          <a
            href={googleMapsUrl(chosen)}
            target="_blank"
            rel="noopener noreferrer"
            data-testid="catalog-map-google"
          >
            {m.catalog_open_google()}
            <ExternalLinkIcon aria-hidden="true" />
          </a>
          <a
            href={appleMapsUrl(chosen)}
            target="_blank"
            rel="noopener noreferrer"
            data-testid="catalog-map-apple"
          >
            {m.catalog_open_apple()}
            <ExternalLinkIcon aria-hidden="true" />
          </a>
        </div>
        <Button
          variant="outline"
          size="sm"
          onclick={() => {
            onOpen(chosen);
          }}
        >
          {m.catalog_open_entry()}
        </Button>
      </section>
    {/if}
    <p class="count">{m.catalog_map_count({ count: places.length })}</p>
    <ul class="places">
      {#each places as entry (entry.id)}
        <li>
          <button
            type="button"
            class="place"
            data-testid="catalog-map-place"
            aria-pressed={entry.id === chosenId}
            onclick={() => (chosenId = entry.id)}
          >
            <span class="name">{entry.title}</span>
            <span class="sub">{entry.placeName || entry.region || catalogName(entry)}</span>
          </button>
        </li>
      {/each}
    </ul>
  </aside>
</div>

<style>
  .taste-map {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(16rem, 22rem);
    gap: 0.75rem;
    min-width: 0;
  }
  .stage {
    position: relative;
    min-width: 0;
    height: clamp(22rem, 68dvh, 60rem);
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: calc(var(--radius) * 1.4);
    background: var(--muted);
  }
  .fallback {
    display: grid;
    place-items: center;
    height: 100%;
    margin: 0;
    padding: 1rem;
    color: var(--muted-foreground);
    font-size: 0.875rem;
    text-align: center;
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    min-width: 0;
    max-height: clamp(22rem, 68dvh, 60rem);
    overflow-y: auto;
  }
  .chosen {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.25rem;
    padding: 0.875rem;
    border: 1px solid var(--border);
    border-radius: calc(var(--radius) * 1.4);
    background: var(--card);
  }
  .chosen p,
  .chosen h2 {
    margin: 0;
  }
  .chosen h2 {
    font-size: 1rem;
    font-weight: 700;
  }
  .kicker,
  .where,
  .count,
  .sub {
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }
  .stars {
    color: var(--option-orange);
  }
  .line {
    font-size: 0.875rem;
  }
  .links {
    display: flex;
    flex-wrap: wrap;
    gap: 0.75rem;
    margin-block: 0.25rem;
  }
  .links a {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    min-height: 2rem;
    color: var(--primary);
    font-size: 0.875rem;
    font-weight: 600;
    text-decoration: underline;
    text-underline-offset: 0.15em;
  }
  .links :global(svg) {
    width: 0.875rem;
    height: 0.875rem;
  }
  .places {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .place {
    display: flex;
    flex-direction: column;
    width: 100%;
    padding: 0.5rem 0.625rem;
    border: 0;
    border-radius: var(--radius-md);
    background: none;
    color: var(--foreground);
    font-size: 0.875rem;
    text-align: start;
    cursor: pointer;
  }
  .place:hover,
  .place[aria-pressed='true'] {
    background: var(--accent);
  }
  .place:focus-visible,
  .links a:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .name,
  .sub {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  /* A phone or a narrow pane: the list under the map. */
  @media (max-width: 52rem) {
    .taste-map {
      grid-template-columns: minmax(0, 1fr);
    }
    .stage {
      height: clamp(18rem, 55dvh, 32rem);
    }
    .side {
      max-height: none;
    }
  }
</style>
