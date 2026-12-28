<!--
  Self-hosted same-origin vector map rendered via lazy-loaded MapLibre GL JS + PMTiles.

  Holds the WebGL `Map` instance in `$state.raw()` with a cancellable async mount
  lifecycle (monotonic `attempt` counter + `AbortController` + deterministic
  `ResizeObserver.disconnect()` and `map.remove()` teardown). Zero requests ever leave
  `window.location.origin`; zero `data:` CSS icons are mounted; Protomaps +
  OpenStreetMap contributors attribution is rendered accessibly in both `ko` and `en`.
-->
<script lang="ts">
  import type * as maplibregl from 'maplibre-gl';
  import { untrack, type Snippet } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { createAsyncEngineLifecycle } from '$lib/logic/async-engine.ts';
  import * as Tooltip from '$lib/ui/tooltip/index.js';

  import { currentTheme } from './map-colors.ts';
  import {
    computeBounds,
    createMapInstance,
    loadMapEngine,
    resetArchiveSource,
    routesToGeoJson,
    supportsWebGL,
    type LoadedMapEngine,
  } from './map-engine.ts';
  import {
    attachMapObservers,
    clearMapMarkers,
    syncMapMarkers,
    type ActiveMarker,
  } from './map-overlays.ts';
  import { clearOffset, fitPadding, pinToShow, type MapBoxes } from './map-sight.ts';
  import { buildBasemapUrls } from './map-style.ts';
  import type { VectorBasemapConfig, VectorMapPin, VectorMapRoute } from './types.ts';

  interface Props {
    basemap: VectorBasemapConfig;
    pins: readonly VectorMapPin[];
    routes?: readonly VectorMapRoute[];
    /** Changes when the visible set should re-fit automatically (e.g. active day or board view). */
    fitKey?: string;
    ariaLabel: string;
    emptyMessage?: string;
    /** Optional test-id prefix for pin elements (`trip-map` -> `trip-map-pin` / `-lodging` / `-planb`). */
    pinTestIdPrefix?: string;
    onSelectPin?: ((pinId: string) => void) | undefined;
    /** Called when WebGL is unavailable or the basemap fails to initialize so caller can fall back. */
    onUnavailable?: (() => void) | undefined;
    /** Extra toolbar buttons appended beside the built-in `+`, `−`, `Fit`, and `2D/3D` controls. */
    tools?: Snippet | undefined;
    /** Optional engine loader override for deterministic unit testing. */
    loadEngine?: (() => Promise<LoadedMapEngine>) | undefined;
    /** Optional WebGL capability check override for deterministic unit testing. */
    checkWebGL?: (() => boolean) | undefined;
  }

  let {
    basemap,
    pins,
    routes = [],
    fitKey = 'default',
    ariaLabel,
    emptyMessage = '',
    pinTestIdPrefix = 'vector-map',
    onSelectPin,
    onUnavailable,
    tools,
    loadEngine = loadMapEngine,
    checkWebGL = supportsWebGL,
  }: Props = $props();

  let canvasHost = $state<HTMLDivElement | undefined>(undefined);
  let toolsHost: HTMLDivElement | undefined;
  let mapInstance = $state.raw<maplibregl.Map | undefined>(undefined);
  let loadedEngine = $state.raw<LoadedMapEngine | undefined>(undefined);
  let ready = $state(false);
  let failed = $state(false);
  let pitch3d = $state(false);

  const lifecycle = createAsyncEngineLifecycle();
  const activeMarkers = new Map<string, ActiveMarker>();
  let mountSignal: AbortSignal | undefined;

  function reportMapError(error: unknown, signal?: AbortSignal): void {
    if (signal?.aborted) return;
    console.error(error);
  }

  const boxes = (): MapBoxes => ({ host: canvasHost, tools: toolsHost });

  function fitToContent(instance: maplibregl.Map, immediate = false): void {
    const bounds = computeBounds(pins, routes);
    if (!bounds) return;
    const [[minLng, minLat], [maxLng, maxLat]] = bounds;
    const duration = immediate ? 0 : 250;
    if (Math.abs(maxLng - minLng) < 1e-4 && Math.abs(maxLat - minLat) < 1e-4) {
      const offset = clearOffset(boxes());
      instance.easeTo({ center: [minLng, minLat], zoom: 13, offset, duration });
      return;
    }
    instance.fitBounds(bounds, { padding: fitPadding(boxes()), maxZoom: 15, duration });
  }

  function goToSelected(instance: maplibregl.Map): void {
    const center = pinToShow(instance, pins, boxes());
    if (center) instance.easeTo({ center, offset: clearOffset(boxes()), duration: 250 });
  }

  function applyRoutes(
    instance: maplibregl.Map,
    activeRoutes: readonly VectorMapRoute[] = routes,
    signal: AbortSignal | undefined = mountSignal,
  ): void {
    const source = instance.getSource<maplibregl.GeoJSONSource>('fvoci-routes');
    if (!source) return;
    void source.setData(routesToGeoJson(activeRoutes)).catch((error: unknown) => {
      reportMapError(error, signal);
    });
  }

  function initialCenterOf(): { center: [number, number]; zoom: number } {
    const bounds = computeBounds(pins, routes);
    if (!bounds) return { center: [126.978, 37.5665], zoom: 2 };
    const rawLng = (bounds[0][0] + bounds[1][0]) / 2;
    const centerLng = rawLng > 180 ? rawLng - 360 : rawLng;
    return {
      center: [centerLng, (bounds[0][1] + bounds[1][1]) / 2],
      zoom: 10,
    };
  }

  const basemapKey = $derived(
    basemap.available && basemap.basePath
      ? `${basemap.basePath}\0${basemap.shareAuth?.containerId ?? ''}\0${basemap.shareAuth?.readToken ?? ''}`
      : '',
  );

  function mountVectorMap(host: HTMLDivElement): (() => void) | undefined {
    const basePath = basemap.basePath;
    const available = basemap.available;
    const shareAuth =
      basemap.shareAuth?.containerId && basemap.shareAuth.readToken
        ? {
            containerId: basemap.shareAuth.containerId,
            readToken: basemap.shareAuth.readToken,
          }
        : undefined;

    if (!checkWebGL()) {
      failed = true;
      onUnavailable?.();
      return undefined;
    }

    const origin = window.location.origin;
    failed = false;
    ready = false;

    return lifecycle.mount({
      load: () => loadEngine(),
      create: (engine, signal) => {
        const theme = currentTheme();
        const initial = initialCenterOf();
        const instance = createMapInstance({
          engine,
          container: host,
          origin,
          basemap: { basePath, available, shareAuth },
          theme,
          initialCenter: initial.center,
          initialZoom: initial.zoom,
          pitch3d,
        });
        loadedEngine = engine;
        mapInstance = instance;
        mountSignal = signal;
        let mountFailed = false;

        instance.on('load', () => {
          if (signal.aborted || mountFailed) return;
          ready = true;
          applyRoutes(instance, routes, signal);
          syncMapMarkers(activeMarkers, instance, engine, pins, pinTestIdPrefix, onSelectPin);
          fitToContent(instance, true);
        });
        instance.on('style.load', () => {
          if (signal.aborted || mountFailed) return;
          applyRoutes(instance, routes, signal);
        });
        instance.on('error', (event: maplibregl.ErrorEvent & { sourceId?: string }) => {
          if (signal.aborted) return;
          const isBasemapOrGlobal = event.sourceId === 'basemap' || event.sourceId === undefined;
          if (!ready && isBasemapOrGlobal) {
            if (mountFailed) return;
            mountFailed = true;
            failed = true;
            resetArchiveSource(
              engine,
              buildBasemapUrls({ origin, basePath, theme, shareAuth }).archiveHttpUrl,
              origin,
            );
            reportMapError(event.error, signal);
            onUnavailable?.();
            return;
          }
          reportMapError(event.error, signal);
        });

        const disconnectObservers = attachMapObservers(
          host,
          instance,
          origin,
          basePath,
          shareAuth,
          theme,
        );
        return { instance, disconnectObservers };
      },
      destroy: ({ instance, disconnectObservers }) => {
        disconnectObservers();
        clearMapMarkers(activeMarkers);
        instance.remove();
        mountSignal = undefined;
        mapInstance = undefined;
        loadedEngine = undefined;
        ready = false;
      },
      onError: (error) => {
        reportMapError(error);
        failed = true;
        onUnavailable?.();
      },
    });
  }

  // Primary WebGL mount lifecycle with monotonic attempt guard + AbortController + teardown.
  $effect(() => {
    const host = canvasHost;
    const key = basemapKey;
    if (!host || !key) return;
    return untrack(() => mountVectorMap(host));
  });

  // Sync routes & markers incrementally without recreating the WebGL context.
  $effect(() => {
    const instance = mapInstance;
    const engine = loadedEngine;
    const currentPins = pins;
    const currentRoutes = routes;
    const selectPin = onSelectPin;
    if (!instance || !engine || !ready) return;
    applyRoutes(instance, currentRoutes, mountSignal);
    syncMapMarkers(activeMarkers, instance, engine, currentPins, pinTestIdPrefix, selectPin);
  });

  const selectedPin = $derived(pins.find((pin) => pin.selected));
  /** Which pin is selected and where: a string, so the same one read again leaves a map the reader moved. */
  const selectedAt = $derived(
    selectedPin ? `${selectedPin.id}:${selectedPin.lng}:${selectedPin.lat}` : '',
  );
  /** What the map was last moved for. */
  let settled: { key: string; at: string } | undefined;

  // Fit again when the caller changes the active view/day key, which brings a selected pin into
  // clear view too: going to it as well would stop the fit. Else go to a pin once it is selected
  // or moved, if it is not in clear view.
  $effect(() => {
    const instance = mapInstance;
    const [last, next] = [settled, { key: fitKey, at: selectedAt }];
    settled = instance && ready ? next : undefined;
    if (!instance || !ready) return;
    untrack(() => {
      if (next.key && next.key !== last?.key) fitToContent(instance);
      else if (next.at && next.at !== last?.at) goToSelected(instance);
    });
  });

  function togglePitch(): void {
    pitch3d = !pitch3d;
    mapInstance?.easeTo({ pitch: pitch3d ? 45 : 0, duration: 250 });
  }
</script>

<div
  class="vm-root"
  role="region"
  aria-label={ariaLabel}
  data-testid="vector-map"
  data-ready={ready ? 'true' : 'false'}
  data-pitch={pitch3d ? '3d' : '2d'}
>
  <div class="vm-canvas" bind:this={canvasHost} data-testid="vector-map-canvas"></div>

  {#if !ready && !failed}
    <p class="vm-status" role="status" data-testid="vector-map-loading">
      {m.trip_map_loading()}
    </p>
  {:else if pins.length === 0 && routes.length === 0 && emptyMessage}
    <p class="vm-status" data-testid="vector-map-empty">{emptyMessage}</p>
  {/if}

  <div class="vm-tools" bind:this={toolsHost}>
    <Tooltip.Tip text={m.trip_zoom_in()}>
      {#snippet child({ props: tipProps }: { props: Record<string, unknown> })}
        <button
          class="vm-tool"
          aria-label={m.trip_zoom_in()}
          data-testid="vector-map-zoom-in"
          {...Tooltip.mergeTipProps(tipProps, {
            type: 'button',
            onclick: () => {
              mapInstance?.zoomIn({ duration: 200 });
            },
          })}
        >
          +
        </button>
      {/snippet}
    </Tooltip.Tip>
    <Tooltip.Tip text={m.trip_zoom_out()}>
      {#snippet child({ props: tipProps }: { props: Record<string, unknown> })}
        <button
          class="vm-tool"
          aria-label={m.trip_zoom_out()}
          data-testid="vector-map-zoom-out"
          {...Tooltip.mergeTipProps(tipProps, {
            type: 'button',
            onclick: () => {
              mapInstance?.zoomOut({ duration: 200 });
            },
          })}
        >
          −
        </button>
      {/snippet}
    </Tooltip.Tip>
    <button
      type="button"
      class="vm-tool vm-tool-wide"
      data-testid="vector-map-fit"
      onclick={() => {
        if (mapInstance) fitToContent(mapInstance);
      }}
    >
      {m.trip_map_fit_all()}
    </button>
    <button
      type="button"
      class="vm-tool vm-tool-wide"
      aria-pressed={pitch3d}
      data-testid="vector-map-pitch"
      onclick={togglePitch}
    >
      {pitch3d ? m.trip_map_pitch_2d() : m.trip_map_pitch_3d()}
    </button>
    {@render tools?.()}
  </div>

  <div
    class="vm-attribution"
    role="contentinfo"
    aria-label={m.trip_map_attribution_label()}
    data-testid="vector-map-attribution"
  >
    <span>{m.trip_map_attribution_data()}:</span>
    <a href="https://protomaps.com" target="_blank" rel="noopener noreferrer">Protomaps</a>
    <span aria-hidden="true">·</span>
    <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener noreferrer">
      © OpenStreetMap contributors
    </a>
  </div>
</div>

<style>
  .vm-root {
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 16rem;
    overflow: hidden;
    border-radius: var(--radius-lg);
    background: color-mix(in oklab, var(--option-blue) 8%, var(--background));
    touch-action: none;
  }
  .vm-canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .vm-status {
    position: absolute;
    inset-inline: 1rem;
    top: 42%;
    z-index: 2;
    pointer-events: none;
    text-align: center;
    font-size: var(--text-sm);
    color: var(--muted-foreground);
  }
  .vm-tools {
    position: absolute;
    right: 0.5rem;
    bottom: 2.25rem;
    z-index: 3;
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.25rem;
  }
  .vm-tool {
    min-width: 2.75rem;
    min-height: 2.75rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--background);
    color: var(--foreground);
    font-size: var(--text-base);
    cursor: pointer;
  }
  .vm-tool-wide {
    padding: 0 0.625rem;
    font-size: var(--text-xs);
  }
  .vm-tool[aria-pressed='true'] {
    background: var(--accent);
  }
  .vm-tool:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .vm-attribution {
    position: absolute;
    right: 0.5rem;
    bottom: 0.35rem;
    z-index: 3;
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0.15rem 0.45rem;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border);
    background: color-mix(in oklab, var(--background) 88%, transparent);
    color: var(--muted-foreground);
    font-size: 0.7rem;
    line-height: 1.3;
  }
  .vm-attribution a {
    color: inherit;
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .vm-attribution a:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  /* Guard against any vendor data-URI background icons so img-src 'self' blob: is never violated. */
  .vm-root :global(.maplibregl-ctrl-icon),
  .vm-root :global(.maplibregl-ctrl-attrib-button) {
    background-image: none;
  }
  .vm-root :global(.vm-pin) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 1.85rem;
    min-height: 1.85rem;
    padding: 0 0.35rem;
    border: 2px solid var(--background);
    border-radius: 9999px;
    background: var(--primary);
    color: var(--primary-foreground);
    font-size: 0.75rem;
    font-weight: 700;
    cursor: pointer;
    box-shadow: 0 1px 4px color-mix(in oklab, var(--foreground) 22%, transparent);
  }
  .vm-root :global(.vm-pin[data-selected]) {
    background: var(--destructive);
    transform: scale(1.12);
  }
  .vm-root :global(.vm-pin[data-kind='lodging']) {
    background: var(--background);
    color: var(--foreground);
    border-color: var(--border);
  }
  .vm-root :global(.vm-pin[data-kind='planb']) {
    background: var(--option-yellow);
    color: var(--foreground);
  }
  .vm-root :global(.vm-pin:focus-visible) {
    outline: 3px solid var(--ring);
    outline-offset: 2px;
  }
</style>
