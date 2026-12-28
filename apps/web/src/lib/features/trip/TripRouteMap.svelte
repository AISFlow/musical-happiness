<!--
  Route map for the visible trip days: renders the lazily loaded self-hosted
  same-origin PMTiles vector map (`VectorMap`) when `basemap` is available, with
  automatic and user-toggleable fallback to the offline SVG route diagram
  (`TripRouteSvg`) and optional organization static map picture (`picture`).
  Stops appear as numbered pins, lodgings as hotel marks, Plan B as stars, and
  legs as measured routes (`routePolyline`) or geodesic curves.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const vectorMapChunk = new LazyChunk(() => import('$lib/components/vector-map/VectorMap.svelte'));
</script>

<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { prefersReducedMotion } from 'svelte/motion';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Room } from '$lib/layout/room.svelte.ts';
  import {
    clampStaticMapSize,
    fitView,
    panBy,
    toScreen,
    zoomAt,
    type MapView,
  } from '$lib/logic/trip-map.ts';
  import { decodePolyline, geodesicPoints } from '$lib/logic/trip-polyline.ts';
  import type { MapBasemapConfig } from '$lib/state/backend.ts';
  import type { GeoPoint } from '$lib/state/trip-types.ts';

  import type { MapMark, MapStop } from './trip-format.ts';
  import { tripVectorPins, tripVectorRoutes } from './trip-map-pins.ts';
  import TripRouteSvg from './TripRouteSvg.svelte';

  interface Props {
    /** The stops shown, each day in order; those without a place are left out. */
    stops: readonly MapStop[];
    numbers: ReadonlyMap<string, number>;
    lodgings: readonly MapMark[];
    planB: readonly MapMark[];
    selected: string | undefined;
    onSelect: (stopId: string) => void;
    /** Changes when the days shown change: the map fits them again. */
    fitKey: string;
    /** A picture of the map from the organization's map service; none where the trip keeps to itself. */
    picture?: ((width: number, height: number, signal: AbortSignal) => Promise<Blob>) | undefined;
    /** Self-hosted same-origin PMTiles vector basemap config, when configured on the server. */
    basemap?: MapBasemapConfig | undefined;
  }

  interface Shot {
    key: string;
    url: string;
  }

  let { stops, numbers, lodgings, planB, selected, onSelect, fitKey, picture, basemap }: Props =
    $props();

  const canVector = $derived(Boolean(basemap?.available && basemap.basePath));
  const basemapKey = $derived(
    `${basemap?.available ? '1' : '0'}:${basemap?.basePath ?? ''}:${basemap?.shareAuth?.containerId ?? ''}:${basemap?.shareAuth?.readToken ?? ''}`,
  );
  const resetFlag = (_key: string): boolean => false;
  let preferSvg = $state(false);
  let vectorFailed = $derived(resetFlag(basemapKey));

  const box = new Room();
  const placed = $derived(
    stops.filter(
      (stop): stop is MapStop & GeoPoint =>
        typeof stop.lat === 'number' && typeof stop.lng === 'number',
    ),
  );
  const everything = $derived<GeoPoint[]>([...placed, ...lodgings, ...planB]);
  const fitted = $derived(fitView(everything, box.width || 320, box.height || 320));
  const reset = (_shown: string): MapView | undefined => undefined;
  /** The days shown and how many points: a string, so a new reading of the same is no change. */
  const shownKey = $derived(`${fitKey}:${String(everything.length)}`);
  /** Where the reader moved the map to; forgotten when other days (or points) are shown. */
  let moved = $derived<MapView | undefined>(reset(shownKey));
  const view = $derived(moved ?? fitted);
  /**
   * Whether the trip may show the service's picture. `picture` is made anew with
   * every reading of the trip, so its being there, not its identity, is what
   * counts: withdrawn, the picture is put away and the vectors are the map.
   */
  const allowed = $derived(picture !== undefined);
  const off = (_allowed: boolean): boolean => false;
  const none = (_allowed: boolean): Shot | undefined => undefined;
  let showPicture = $derived(off(allowed));
  const showVector = $derived(canVector && !preferSvg && !vectorFailed && !showPicture);
  $effect(() => {
    if (showVector) vectorMapChunk.ensure();
  });
  /** The last picture come, and the days (`fitKey`) it is of. */
  let shot = $derived(none(allowed));
  /** A picture is of the days it was asked for: other days shown, it is not theirs. */
  const pictureUrl = $derived(shot?.key === fitKey ? shot.url : undefined);
  let pictureFailed = $state(false);
  /** Pictures asked; an answer to an older ask than the last is dropped. */
  let pictureTurn = 0;
  let asking: string | undefined;
  let pendingController: AbortController | undefined;
  /**
   * The object URL of the picture held, made and revoked here and not by an effect: one that
   * follows the state would not have run yet if the map is folded away, or the picture
   * withdrawn, in the turn the URL was made in, and nothing would then revoke it.
   */
  let held: string | undefined;
  function release(): void {
    if (held !== undefined) URL.revokeObjectURL(held);
    held = undefined;
  }
  // An answer that comes once the map is gone is of an ask older than any: dropped, so that no
  // object URL is made after the release below, which nothing would revoke.
  onDestroy(() => {
    pictureTurn += 1;
    pendingController?.abort();
    pendingController = undefined;
    release();
  });

  const legs = $derived(
    placed.flatMap((stop, index) => {
      const before = placed[index - 1];
      if (before?.dayDate !== stop.dayDate) return [];
      const decoded = stop.routePolyline ? decodePolyline(stop.routePolyline) : [];
      const line = decoded.length >= 2 ? decoded : geodesicPoints(before, stop, 16);
      return [{ id: stop.id, line, stop }];
    }),
  );

  const readPins = $derived(
    showVector ? tripVectorPins(placed, numbers, lodgings, planB, selected) : [],
  );
  const pinsText = $derived(JSON.stringify(readPins));
  /** Anew only when a pin changes: `VectorMap` goes over its markers again with each new list. */
  const vectorPins = $derived(pinsText === '[]' ? [] : untrack(() => readPins));
  const vectorRoutes = $derived(showVector ? tripVectorRoutes(legs) : []);

  const GLIDE_MS = 250;
  /** The next step of a glide on its way. */
  let gliding = 0;
  /** Moves the map at once: what the reader does ends a glide. */
  function move(to: MapView | undefined): void {
    cancelAnimationFrame(gliding);
    moved = to;
  }
  /** Moves the map by so many pixels, over a moment unless the reader asked for less motion. */
  function glide(x: number, y: number): void {
    const from = view;
    if (prefersReducedMotion.current) {
      move(panBy(from, x, y));
      return;
    }
    const start = performance.now();
    const step = (now: number): void => {
      const part = Math.min(1, Math.max(0, now - start) / GLIDE_MS);
      const done = 1 - (1 - part) ** 3;
      moved = panBy(from, x * done, y * done);
      if (part < 1) gliding = requestAnimationFrame(step);
    };
    gliding = requestAnimationFrame(step);
  }

  // Brings the pin of a stop chosen (here or in the timeline) to the middle when it is off the
  // map: as it is chosen or other days are shown, not as the trip is read again.
  $effect(() => {
    const [chosen, shownNow] = [selected, shownKey];
    if (chosen === undefined || shownNow === '') return;
    untrack(() => {
      const stop = placed.find((one) => one.id === chosen);
      if (!stop || box.width === 0) return;
      const point = toScreen(stop, view, box.width, box.height);
      if (point.x < 24 || point.y < 24 || point.x > box.width - 24 || point.y > box.height - 24) {
        glide(box.width / 2 - point.x, box.height / 2 - point.y);
      }
    });
    return () => {
      cancelAnimationFrame(gliding);
    };
  });

  let dragging: { x: number; y: number; id: number } | undefined;
  function onpointerdown(event: PointerEvent): void {
    if ((event.target as Element).closest('[data-pin]')) return;
    dragging = { x: event.clientX, y: event.clientY, id: event.pointerId };
    (event.currentTarget as Element).setPointerCapture(event.pointerId);
  }
  function onpointermove(event: PointerEvent): void {
    if (dragging?.id !== event.pointerId) return;
    move(panBy(view, event.clientX - dragging.x, event.clientY - dragging.y));
    dragging = { ...dragging, x: event.clientX, y: event.clientY };
  }
  function onpointerup(): void {
    dragging = undefined;
  }
  function onwheel(event: WheelEvent): void {
    event.preventDefault();
    const rect = (event.currentTarget as Element).getBoundingClientRect();
    move(
      zoomAt(
        view,
        event.deltaY < 0 ? 1.25 : 0.8,
        event.clientX - rect.left,
        event.clientY - rect.top,
        box.width,
        box.height,
      ),
    );
  }
  const zoom = (factor: number): void => {
    move(zoomAt(view, factor, box.width / 2, box.height / 2, box.width, box.height));
  };

  async function askPicture(
    ask: (width: number, height: number, signal: AbortSignal) => Promise<Blob>,
    key: string,
    width: number,
    height: number,
  ) {
    pictureTurn += 1;
    const mine = pictureTurn;
    pendingController?.abort();
    const controller = new AbortController();
    pendingController = controller;
    asking = key;
    pictureFailed = false;
    try {
      const blob = await ask(width, height, controller.signal);
      // Kept only for the days still shown: a slow answer for others does not replace theirs.
      if (mine === pictureTurn && allowed && key === fitKey) {
        release();
        held = URL.createObjectURL(blob);
        shot = { key, url: held };
      }
    } catch {
      if (mine !== pictureTurn || controller.signal.aborted) return;
      pictureFailed = true;
      showPicture = false;
    } finally {
      if (mine === pictureTurn) {
        asking = undefined;
        pendingController = undefined;
      }
    }
  }
  // Shown, the picture of the days shown is asked for once the map has layout dimensions.
  $effect(() => {
    const ask = picture;
    const key = fitKey;
    const width = Math.round(box.width);
    const height = Math.round(box.height);
    if (!showPicture || !ask) {
      pendingController?.abort();
      pendingController = undefined;
      asking = undefined;
      return;
    }
    if (width <= 0 || height <= 0 || pictureUrl || asking === key) return;
    const size = clampStaticMapSize(width, height);
    void untrack(() => askPicture(ask, key, size.width, size.height));
  });
  // The picture withdrawn (and with it the one come): the URL held is of no use.
  $effect(() => {
    if (shot === undefined) release();
  });
</script>

<div class="map" data-testid="trip-map" {@attach box.attach}>
  {#if showPicture && pictureUrl}
    <img
      class="map-picture"
      src={pictureUrl}
      alt={m.trip_map_picture()}
      data-testid="trip-map-picture"
    />
  {:else if showVector && basemap && vectorMapChunk.value}
    {@const VectorMap = vectorMapChunk.value}
    <VectorMap
      {basemap}
      pins={vectorPins}
      routes={vectorRoutes}
      fitKey={shownKey}
      ariaLabel={m.trip_route_map()}
      emptyMessage={m.trip_map_empty()}
      pinTestIdPrefix="trip-map"
      onSelectPin={(id: string) => {
        if (!id.startsWith('lodging:') && !id.startsWith('planb:')) onSelect(id);
      }}
      onUnavailable={() => {
        vectorFailed = true;
      }}
    >
      {#snippet tools()}
        <button
          type="button"
          class="map-tool map-fit"
          data-testid="trip-map-vector-toggle"
          onclick={() => (preferSvg = true)}
        >
          {m.trip_map_svg_toggle()}
        </button>
        {#if picture}
          <button
            type="button"
            class="map-tool map-fit"
            aria-pressed={showPicture}
            data-testid="trip-map-picture-toggle"
            onclick={() => (showPicture = !showPicture)}
          >
            {m.trip_map_picture_toggle()}
          </button>
        {/if}
      {/snippet}
    </VectorMap>
  {:else}
    <TripRouteSvg
      width={box.width}
      height={box.height}
      {view}
      {placed}
      {numbers}
      {lodgings}
      {planB}
      {legs}
      {selected}
      empty={everything.length === 0}
      {onSelect}
      {onpointerdown}
      {onpointermove}
      {onpointerup}
      {onwheel}
    />
  {/if}
  {#if !(showVector && basemap && vectorMapChunk.value)}
    <div class="map-tools">
      <button
        type="button"
        class="map-tool"
        aria-label={m.trip_zoom_in()}
        onclick={() => {
          zoom(1.5);
        }}
      >
        +
      </button>
      <button
        type="button"
        class="map-tool"
        aria-label={m.trip_zoom_out()}
        onclick={() => {
          zoom(1 / 1.5);
        }}
      >
        −
      </button>
      <button
        type="button"
        class="map-tool map-fit"
        data-testid="trip-map-fit"
        onclick={() => {
          move(undefined);
        }}
      >
        {m.trip_fit_day()}
      </button>
      {#if canVector && !vectorFailed}
        <button
          type="button"
          class="map-tool map-fit"
          data-testid="trip-map-vector-toggle"
          onclick={() => {
            showPicture = false;
            preferSvg = false;
            if (vectorMapChunk.failed) vectorMapChunk.retry();
            else vectorMapChunk.ensure();
          }}
        >
          {m.trip_map_vector_toggle()}
        </button>
      {/if}
      {#if picture}
        <button
          type="button"
          class="map-tool map-fit"
          aria-pressed={showPicture}
          data-testid="trip-map-picture-toggle"
          onclick={() => (showPicture = !showPicture)}
        >
          {m.trip_map_picture_toggle()}
        </button>
      {/if}
    </div>
  {/if}
  {#if pictureFailed}<p class="map-note" role="status">{m.trip_map_picture_failed()}</p>{/if}
</div>

<style>
  .map {
    position: relative;
    width: 100%;
    height: 100%;
    /* Lower where the pane says so (`TripMapPane`), and the vector map in it. */
    min-height: var(--trip-map-min, 16rem);
    overflow: hidden;
    border-radius: var(--radius-lg);
    background: color-mix(in oklab, var(--option-blue) 8%, var(--background));
    touch-action: none;
  }
  .map :global(.vm-root) {
    min-height: 0;
  }
  /*
    Over a phone's timeline (`TripMapPane`) the map is low, and two rows of buttons would cover
    half of it: they stay in one, which scrolls sideways where they are wider than the map.
  */
  @media (max-width: 1023.98px) and (min-height: 36rem) {
    .map :global(.vm-tools) {
      flex-wrap: nowrap;
      justify-content: flex-start;
      max-width: calc(100% - 1rem);
      overflow-x: auto;
      scrollbar-width: thin;
      touch-action: pan-x;
    }
    .map :global(.vm-tools > *) {
      flex: none;
    }
    .map :global(.vm-tools > :focus-visible) {
      outline-offset: -2px;
    }
  }
  /* What the basemap is made of stays on one line under the buttons, on the narrowest phones too. */
  .map :global(.vm-attribution) {
    white-space: nowrap;
  }
  @media (max-width: 22rem) {
    .map :global(.vm-attribution > :first-child) {
      display: none;
    }
  }
  /* The chosen pin over those beside it: MapLibre puts them in the order they came. */
  .map :global(.vm-pin[data-selected]) {
    z-index: 1;
  }
  .map-picture {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .map-note {
    position: absolute;
    inset-inline: 0;
    bottom: 3.5rem;
    padding: 0 1rem;
    text-align: center;
    font-size: var(--text-sm);
    color: var(--muted-foreground);
  }
  .map-tools {
    position: absolute;
    right: 0.5rem;
    bottom: 0.5rem;
    display: flex;
    gap: 0.25rem;
  }
  .map-tool {
    min-width: 2.75rem;
    min-height: 2.75rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--background);
    font-size: var(--text-base);
  }
  .map-fit {
    padding: 0 0.625rem;
    font-size: var(--text-xs);
  }
  .map-tool[aria-pressed='true'] {
    background: var(--accent);
  }
  .map-tool:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
</style>
