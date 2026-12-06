<!--
  Board Map view (`ViewType === 'map'`), fetched lazily when opened via `BoardPage`.

  Plots every card with coordinates or map URLs in its `text`/`url` properties as
  interactive pins and draws multi-point cards as ordered route polylines on the
  self-hosted same-origin vector map (`VectorMap`), with an accessible card list and
  graceful fallback when WebGL or a PMTiles basemap is unavailable.
-->
<script lang="ts">
  import VectorMap from '$lib/components/vector-map/VectorMap.svelte';
  import type {
    VectorBasemapConfig,
    VectorMapPin,
    VectorMapRoute,
  } from '$lib/components/vector-map/types.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { extractBoardLocations } from '$lib/logic/board-locations.ts';
  import type { BoardView, Card } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';

  interface Props {
    board: BoardStore;
    view: BoardView;
    cards: readonly Card[];
    cardHref: (cardId: string) => string;
    onOpenCard: (cardId: string) => void;
  }

  let { board, view, cards, cardHref, onOpenCard }: Props = $props();

  let basemap = $state<VectorBasemapConfig>({ basePath: '', available: false });
  let vectorFailed = $state(false);
  let selectedCardId = $state<string | undefined>(undefined);

  $effect(() => {
    const source = board.workspace.backend;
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

  const locations = $derived(extractBoardLocations(cards, board.board?.cardProperties ?? []));

  const pins = $derived<VectorMapPin[]>(
    locations.points.map((point, index) => ({
      id: point.id,
      lat: point.lat,
      lng: point.lng,
      label: `${point.cardTitle || m['KanbanCard.untitled']()} · ${point.label}`,
      badge: String(index + 1),
      kind: 'card',
      selected: selectedCardId === point.cardId,
    })),
  );

  const routes = $derived<VectorMapRoute[]>(
    locations.routes.map((route) => ({
      id: route.id,
      points: route.points.map((point) => ({ lat: point.lat, lng: point.lng })),
      label: route.cardTitle,
    })),
  );

  const pointById = $derived(new Map(locations.points.map((point) => [point.id, point])));
  const mappedCards = $derived.by(() => {
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- local temporary accumulator, not reactive state
    const byCard = new Map<
      string,
      { cardId: string; title: string; count: number; firstPin: number; lat: number; lng: number }
    >();
    for (const [index, point] of locations.points.entries()) {
      const existing = byCard.get(point.cardId);
      if (existing) {
        existing.count += 1;
        continue;
      }
      byCard.set(point.cardId, {
        cardId: point.cardId,
        title: point.cardTitle || m['KanbanCard.untitled'](),
        count: 1,
        firstPin: index + 1,
        lat: point.lat,
        lng: point.lng,
      });
    }
    return [...byCard.values()];
  });

  const fitKey = $derived(
    `${view.id}:${pins.map((pin) => `${pin.lat.toFixed(5)},${pin.lng.toFixed(5)}`).join('|')}`,
  );

  function selectPin(pinId: string): void {
    const found = pointById.get(pinId);
    if (!found) return;
    selectedCardId = found.cardId;
    onOpenCard(found.cardId);
  }
</script>

<div class="board-map" data-testid="board-map-view" data-view-id={view.id}>
  <div class="board-map-stage">
    {#if basemap.available && !vectorFailed}
      <VectorMap
        {basemap}
        {pins}
        {routes}
        {fitKey}
        ariaLabel={view.title || m.viewheader_new_map_title()}
        emptyMessage={m.trip_map_board_empty()}
        pinTestIdPrefix="board-map"
        onSelectPin={selectPin}
        onUnavailable={() => {
          vectorFailed = true;
        }}
      />
    {:else}
      <div class="board-map-fallback" data-testid="board-map-fallback">
        {#if mappedCards.length === 0}
          <p class="text-sm text-muted-foreground">{m.trip_map_board_empty()}</p>
        {:else}
          <p class="text-xs text-muted-foreground">
            {m.trip_map_board_pins({ count: locations.points.length })}
            {#if locations.routes.length > 0}
              · {m.trip_map_board_routes({ count: locations.routes.length })}
            {/if}
          </p>
        {/if}
      </div>
    {/if}
  </div>

  {#if mappedCards.length > 0}
    <aside class="board-map-list" aria-label={m.viewheader_new_map_title()}>
      <div class="board-map-summary" data-testid="board-map-summary">
        <span>{m.trip_map_board_pins({ count: locations.points.length })}</span>
        {#if locations.routes.length > 0}
          <span>· {m.trip_map_board_routes({ count: locations.routes.length })}</span>
        {/if}
      </div>
      <ul class="board-map-cards">
        {#each mappedCards as item (item.cardId)}
          <li>
            <a
              href={cardHref(item.cardId)}
              class="board-map-card"
              data-testid="board-map-card"
              data-selected={selectedCardId === item.cardId ? '' : undefined}
              onclick={(event) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                event.preventDefault();
                selectedCardId = item.cardId;
                onOpenCard(item.cardId);
              }}
            >
              <span class="board-map-badge">{item.firstPin}</span>
              <span class="min-w-0 flex-1 truncate">{item.title}</span>
              <span class="board-map-coords">
                {item.lat.toFixed(3)}, {item.lng.toFixed(3)}
              </span>
            </a>
          </li>
        {/each}
      </ul>
    </aside>
  {/if}
</div>

<style>
  .board-map {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    gap: 0.75rem;
    padding: 0.75rem;
  }
  @media (min-width: 64rem) {
    .board-map {
      flex-direction: row;
    }
  }
  .board-map-stage {
    position: relative;
    flex: 1 1 auto;
    min-width: 0;
    min-height: 18rem;
  }
  .board-map-fallback {
    display: grid;
    place-items: center;
    height: 100%;
    padding: 1.5rem;
    text-align: center;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--muted);
  }
  .board-map-list {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    max-height: 14rem;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--background);
    padding: 0.5rem;
  }
  @media (min-width: 64rem) {
    .board-map-list {
      width: 18rem;
      max-height: none;
    }
  }
  .board-map-summary {
    display: flex;
    gap: 0.35rem;
    padding: 0.25rem 0.5rem;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--muted-foreground);
  }
  .board-map-cards {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .board-map-card {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-height: 2.5rem;
    padding: 0.35rem 0.5rem;
    border-radius: var(--radius-md);
    color: var(--foreground);
    font-size: var(--text-sm);
    text-decoration: none;
  }
  .board-map-card:hover,
  .board-map-card[data-selected] {
    background: var(--accent);
  }
  .board-map-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 1.5rem;
    height: 1.5rem;
    flex: none;
    border-radius: 9999px;
    background: var(--primary);
    color: var(--primary-foreground);
    font-size: var(--text-xs);
    font-weight: 700;
  }
  .board-map-coords {
    flex: none;
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
    color: var(--muted-foreground);
  }
</style>
