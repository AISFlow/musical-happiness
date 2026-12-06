<!--
  Lazy location/route vector map rendered inside an open board card when the user
  expands a card containing coordinates or map URLs (`CardContent.svelte`).
-->
<script lang="ts">
  import VectorMap from '$lib/components/vector-map/VectorMap.svelte';
  import type {
    VectorBasemapConfig,
    VectorMapPin,
    VectorMapRoute,
  } from '$lib/components/vector-map/types.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardCardPoint } from '$lib/logic/board-locations.ts';
  import type { Backend } from '$lib/state/backend.ts';

  interface Props {
    backend: Backend;
    cardId: string;
    cardTitle: string;
    points: readonly BoardCardPoint[];
  }

  let { backend, cardId, cardTitle, points }: Props = $props();

  let basemap = $state<VectorBasemapConfig>({ basePath: '', available: false });
  let vectorFailed = $state(false);
  let selectedId = $state<string | undefined>(undefined);

  $effect(() => {
    const source = backend;
    if (!source.mapBasemap) {
      basemap = { basePath: '', available: false };
      return;
    }
    let active = true;
    void source
      .mapBasemap()
      .then((resolved) => {
        if (!active) return;
        basemap = resolved;
        vectorFailed = false;
      })
      .catch(() => {
        if (!active) return;
        basemap = { basePath: '', available: false };
      });
    return () => {
      active = false;
    };
  });

  const pins = $derived<VectorMapPin[]>(
    points.map((point) => ({
      id: point.id,
      lat: point.lat,
      lng: point.lng,
      label: `${point.order}. ${point.label}`,
      badge: String(point.order),
      kind: 'card',
      selected: selectedId === point.id,
    })),
  );

  const routes = $derived<VectorMapRoute[]>(
    points.length >= 2
      ? [
          {
            id: `card-route:${cardId}`,
            points: points.map((point) => ({ lat: point.lat, lng: point.lng })),
            label: cardTitle,
          },
        ]
      : [],
  );
  const fitKey = $derived(
    `${cardId}:${points.map((point) => `${point.lat.toFixed(5)},${point.lng.toFixed(5)}`).join('|')}`,
  );
</script>

<div class="card-loc-map" data-testid="card-location-map">
  {#if basemap.available && !vectorFailed}
    <VectorMap
      {basemap}
      {pins}
      {routes}
      {fitKey}
      ariaLabel={cardTitle || m.trip_map_card_title()}
      pinTestIdPrefix="card-map"
      onSelectPin={(id: string) => {
        selectedId = id;
      }}
      onUnavailable={() => {
        vectorFailed = true;
      }}
    />
  {:else}
    <ul class="card-loc-fallback" data-testid="card-location-fallback">
      {#each points as point (point.id)}
        <li>
          <strong>{point.order}. {point.label}</strong>
          <span class="text-muted-foreground">
            ({point.lat.toFixed(5)}, {point.lng.toFixed(5)})
          </span>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .card-loc-map {
    height: 18rem;
    width: 100%;
  }
  .card-loc-fallback {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
    margin: 0;
    padding: 0.75rem 1rem;
    list-style: none;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--muted);
    font-size: var(--text-sm);
  }
</style>
