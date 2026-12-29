<!--
  The taste map: every place the filters keep, on the self-hosted vector map
  (`VectorMap`, its engine fetched with this file), beside the list of the
  places. A pin or a place chosen shows its entry with links to it in Google
  Maps and Apple Maps, which the reader follows: nothing here asks a map
  service. Many places may be gathered into clusters (`catalog-map-clusters.ts`),
  each opened to the places in it, and narrowed to a region, which the map then
  goes to. Without WebGL or a basemap, the list alone is shown, and does it all.
  Where there are more places than one page holds, it says it shows the first.
-->
<script lang="ts">
  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
  import { tick } from 'svelte';

  import VectorMap from '$lib/components/vector-map/VectorMap.svelte';
  import type { VectorBasemapConfig, VectorMapPin } from '$lib/components/vector-map/types.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import type { CatalogEntry } from '$lib/state/catalog-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import {
    clusterPlaces,
    CLUSTERS_FROM,
    regionTallies,
    type PlaceCluster,
    type PlacedEntry,
  } from './catalog-map-clusters.ts';
  import { appleMapsUrl, googleMapsUrl, isIn, placed, starsNumber, starsText } from './catalog.ts';
  import CatalogMapCluster from './CatalogMapCluster.svelte';
  import CatalogMapTools from './CatalogMapTools.svelte';

  interface Props {
    workspace: Workspace;
    entries: readonly CatalogEntry[];
    /** Whether the filters keep more places than `entries` has. */
    isPartial?: boolean;
    /** The region the places are narrowed to; empty for all of them. */
    region?: string;
    catalogName: (entry: CatalogEntry) => string;
    onOpen: (entry: CatalogEntry) => void;
  }

  let {
    workspace,
    entries,
    isPartial = false,
    region = $bindable(''),
    catalogName,
    onOpen,
  }: Props = $props();

  const REGIONS_OFFERED = 8;

  let basemap = $state<VectorBasemapConfig>({ basePath: '', available: false });
  let vectorFailed = $state(false);
  let chosenId = $state<string | undefined>(undefined);
  let clusterId = $state<string | undefined>(undefined);
  let gathered = $state(false);
  let detail = $state<HTMLElement | undefined>(undefined);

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
  /**
   * The regions offered: those of the most places, and the one chosen, to be let go of. None
   * where one holds every place, which would tell nothing apart.
   */
  const regions = $derived.by(() => {
    const all = regionTallies(places);
    if (region === '' && all[0]?.count === places.length) return [];
    return all.filter(({ name }, at) => at < REGIONS_OFFERED || name === region);
  });
  const within = $derived(places.filter((entry) => isIn(entry, region)));
  const shown = $derived(within.length > 0 ? within : places);
  // With no place in it, a region is let go of: other filters would bring it back unasked.
  $effect(() => {
    if (region !== '' && within.length === 0) region = '';
  });
  const chosen = $derived(shown.find((entry) => entry.id === chosenId));

  const canCluster = $derived(places.length >= CLUSTERS_FROM);
  const clusters = $derived(gathered && canCluster ? clusterPlaces(shown) : undefined);
  /** The cluster opened; with a place chosen, the one it is in, wherever it was moved to. */
  const cluster = $derived(
    clusters?.find(
      (one) => one.count > 1 && (chosen ? one.entries.includes(chosen) : one.id === clusterId),
    ),
  );

  const pins = $derived<VectorMapPin[]>(
    clusters
      ? clusters.flatMap((one) => (one.count === 1 ? one.entries.map(pinOf) : [clusterPin(one)]))
      : shown.map(pinOf),
  );
  const fitKey = $derived(shown.map((entry) => entry.id).join('|'));

  function pinOf(entry: PlacedEntry): VectorMapPin {
    return {
      id: entry.id,
      lat: entry.lat,
      lng: entry.lng,
      label: entry.placeName ? `${entry.title} · ${entry.placeName}` : entry.title,
      badge: entry.ratingHalf === null ? undefined : starsNumber(entry.ratingHalf),
      kind: 'card',
      selected: entry.id === chosenId,
    };
  }

  function clusterPin(one: PlaceCluster): VectorMapPin {
    return {
      id: one.id,
      lat: one.lat,
      lng: one.lng,
      label: `${areaName(one)} · ${m.catalog_map_count({ count: one.count })}`,
      badge: String(one.count),
      kind: 'card',
      selected: one.id === cluster?.id,
    };
  }

  /** The region of a cluster, and what it is near where that is no name of its own. */
  function areaName({ id, regionLabel, topTitle }: PlaceCluster): string {
    const isShared = clusters?.some((one) => one.id !== id && one.regionLabel === regionLabel);
    if (regionLabel !== '' && !isShared) return regionLabel;
    return [regionLabel, m.catalog_map_near({ title: topTitle })].filter(Boolean).join(' · ');
  }
  const placeOf = (entry: PlacedEntry): string =>
    entry.placeName || entry.region || catalogName(entry);

  function choosePin(id: string): void {
    const opened = clusters?.find((one) => one.id === id);
    if (opened) {
      void turnTo(opened);
      return;
    }
    clusterId = undefined;
    chosenId = id;
  }

  function pickRegion(name: string): void {
    region = name;
    clusterId = undefined;
    chosenId = undefined;
  }

  /**
   * Shows a cluster, or a place in it. The focus goes to what is shown: its buttons are the next
   * stops, it comes into view on a phone, and the button pressed may be gone with what it was in.
   */
  async function turnTo(opened: PlaceCluster, entry?: PlacedEntry): Promise<void> {
    clusterId = opened.id;
    chosenId = entry?.id;
    await tick();
    detail?.focus();
  }
</script>

{#snippet place(entry: PlacedEntry)}
  <li>
    <button
      type="button"
      class="place"
      data-testid="catalog-map-place"
      aria-pressed={entry.id === chosenId}
      onclick={() => {
        choosePin(entry.id);
      }}
    >
      <span class="name">{entry.title}</span>
      <span class="sub">{placeOf(entry)}</span>
    </button>
  </li>
{/snippet}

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
        onSelectPin={choosePin}
        onUnavailable={() => (vectorFailed = true)}
      />
    {:else}
      <p class="fallback" data-testid="catalog-map-fallback">
        {places.length === 0 ? m.catalog_map_empty() : m.catalog_map_unavailable()}
      </p>
    {/if}
  </div>

  <aside class="side" aria-label={m.catalog_map_places()}>
    {#if isPartial}
      <p class="count" data-testid="catalog-map-partial">
        {m.catalog_map_partial({ count: new Intl.NumberFormat(getLocale()).format(places.length) })}
      </p>
    {/if}
    <CatalogMapTools
      {canCluster}
      bind:clustered={gathered}
      {regions}
      {region}
      onRegion={pickRegion}
    />
    <div class="detail" tabindex="-1" bind:this={detail}>
      {#if chosen}
        <section class="chosen" data-testid="catalog-map-chosen" aria-live="polite">
          {#if cluster}
            {@const back = m.catalog_map_back({ area: areaName(cluster) })}
            <Button
              variant="ghost"
              size="sm"
              class="max-w-full"
              title={back}
              data-testid="catalog-map-back"
              onclick={() => void turnTo(cluster)}
            >
              <ArrowLeftIcon aria-hidden="true" />
              <span class="name">{back}</span>
            </Button>
          {/if}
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
      {:else if cluster}
        <CatalogMapCluster
          {cluster}
          name={areaName(cluster)}
          {placeOf}
          onChoose={(entry: PlacedEntry) => void turnTo(cluster, entry)}
        />
      {/if}
    </div>
    <p class="count">{m.catalog_map_count({ count: shown.length })}</p>
    <ul class="places">
      {#if clusters}
        {#each clusters as one (one.id)}
          {#if one.count === 1}
            {#each one.entries as entry (entry.id)}{@render place(entry)}{/each}
          {:else}
            <li>
              <button
                type="button"
                class="place"
                data-testid="catalog-map-cluster"
                aria-pressed={one.id === cluster?.id}
                onclick={() => {
                  choosePin(one.id);
                }}
              >
                <span class="name">{areaName(one)}</span>
                <span class="sub">
                  {m.catalog_map_count({ count: one.count })}
                  {#if one.averageRatingHalf !== null}
                    · {m.catalog_map_average({ stars: starsNumber(one.averageRatingHalf) })}
                  {/if}
                </span>
              </button>
            </li>
          {/if}
        {/each}
      {:else}
        {#each shown as entry (entry.id)}{@render place(entry)}{/each}
      {/if}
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
  .detail {
    flex: none;
    outline: none;
  }
  .detail:empty {
    display: none;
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
    overflow-wrap: anywhere;
  }
  .chosen h2 {
    font-size: 1rem;
    font-weight: 600;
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
