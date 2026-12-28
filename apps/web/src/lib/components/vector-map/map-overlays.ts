/**
 * DOM marker reconciliation, whether a pin is well in sight, and ResizeObserver / theme
 * MutationObserver lifecycle helpers for `VectorMap.svelte`.
 */
import type * as maplibregl from 'maplibre-gl';

import { currentTheme } from './map-colors.ts';
import type { LoadedMapEngine } from './map-engine.ts';
import { buildVectorMapStyle } from './map-style.ts';
import type { MapTheme, VectorBasemapConfig, VectorMapPin } from './types.ts';

export interface ActiveMarker {
  marker: maplibregl.Marker;
  button: HTMLButtonElement;
  onSelectPin: ((pinId: string) => void) | undefined;
}

/** How near an edge of the map a selected pin may stand, in pixels. */
const PIN_INSET = { side: 48, bottom: 56 };
/** How near the buttons over the map its middle may come: half a pin, and a gap. */
const TOOLS_GAP = 20;
/** The room a fit leaves, more than the inset: a pin at the edge of what was fitted is well in sight. */
const FIT_PADDING = { top: 56, right: 56, bottom: 64, left: 56 };

/** The room a fit leaves in `host`: above the buttons too (`tools`), where that leaves a third of the map. */
export function fitPadding(
  host: HTMLElement | undefined,
  tools: HTMLElement | undefined,
): typeof FIT_PADDING {
  const height = host?.clientHeight ?? 0;
  if (height <= 0 || !tools?.offsetWidth) return FIT_PADDING;
  const above = height - tools.offsetTop + TOOLS_GAP + FIT_PADDING.bottom - PIN_INSET.bottom;
  const bottom = Math.max(FIT_PADDING.bottom, above);
  return height - FIT_PADDING.top - bottom < height / 3 ? FIT_PADDING : { ...FIT_PADDING, bottom };
}

/**
 * Whether a pin at `at` is in sight, clear of the edges of the map and of the buttons over it
 * (`tools`); by the bounds alone where `host`, the map's box, is not laid out.
 */
export function pinInSight(
  instance: maplibregl.Map,
  at: [number, number],
  host: HTMLElement | undefined,
  tools: HTMLElement | undefined,
): boolean {
  if (!instance.getBounds().contains(at)) return false;
  const [width, height] = [host?.clientWidth ?? 0, host?.clientHeight ?? 0];
  if (width <= 0 || height <= 0) return true;
  const { x, y } = instance.project(at);
  if (x < PIN_INSET.side || x > width - PIN_INSET.side) return false;
  if (y < PIN_INSET.side || y > height - PIN_INSET.bottom) return false;
  if (!tools?.offsetWidth) return true;
  return x < tools.offsetLeft - TOOLS_GAP || y < tools.offsetTop - TOOLS_GAP;
}

export function pinTestId(prefix: string, kind: VectorMapPin['kind']): string {
  if (kind === 'lodging') return `${prefix}-lodging`;
  if (kind === 'planb') return `${prefix}-planb`;
  return `${prefix}-pin`;
}

function updatePinButton(button: HTMLButtonElement, pin: VectorMapPin, prefix: string): void {
  button.dataset.pin = pin.id;
  button.dataset.kind = pin.kind;
  button.dataset.testid = pinTestId(prefix, pin.kind);
  if (pin.selected) button.dataset.selected = '';
  else delete button.dataset.selected;
  button.setAttribute('aria-label', pin.label);
  button.setAttribute('aria-pressed', pin.selected ? 'true' : 'false');
  button.title = pin.label;
  button.textContent = pin.badge ?? '';
}

/** Reconciles DOM markers incrementally against `pins` without recreating unchanged pins. */
export function syncMapMarkers(
  activeMarkers: Map<string, ActiveMarker>,
  instance: maplibregl.Map,
  engine: LoadedMapEngine,
  pins: readonly VectorMapPin[],
  prefix: string,
  onSelectPin?: (pinId: string) => void,
): void {
  const nextIds = new Set(pins.map((pin) => pin.id));
  for (const [id, entry] of activeMarkers) {
    if (!nextIds.has(id)) {
      entry.marker.remove();
      activeMarkers.delete(id);
    }
  }
  for (const pin of pins) {
    const existing = activeMarkers.get(pin.id);
    if (existing) {
      existing.onSelectPin = onSelectPin;
      updatePinButton(existing.button, pin, prefix);
      existing.marker.setLngLat([pin.lng, pin.lat]);
      continue;
    }
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'vm-pin';
    updatePinButton(button, pin, prefix);
    const marker = new engine.maplibregl.Marker({ element: button, anchor: 'center' })
      .setLngLat([pin.lng, pin.lat])
      .addTo(instance);
    const entry: ActiveMarker = { marker, button, onSelectPin };
    button.addEventListener('click', () => {
      entry.onSelectPin?.(pin.id);
    });
    activeMarkers.set(pin.id, entry);
  }
}

/** Removes every active marker from the map and empties the registry. */
export function clearMapMarkers(activeMarkers: Map<string, ActiveMarker>): void {
  for (const entry of activeMarkers.values()) entry.marker.remove();
  activeMarkers.clear();
}

/**
 * Observes container resize (`ResizeObserver`) and document `.dark` theme toggles
 * (`MutationObserver`), returning a deterministic disconnect callback.
 */
export function attachMapObservers(
  host: HTMLDivElement,
  instance: maplibregl.Map,
  origin: string,
  basePath: string,
  shareAuth: VectorBasemapConfig['shareAuth'],
  initialTheme: MapTheme,
): () => void {
  let theme = initialTheme;
  let resizeObserver: ResizeObserver | undefined;
  if (typeof ResizeObserver !== 'undefined') {
    resizeObserver = new ResizeObserver(() => {
      instance.resize();
    });
    resizeObserver.observe(host);
  }
  let themeObserver: MutationObserver | undefined;
  if (typeof MutationObserver !== 'undefined') {
    themeObserver = new MutationObserver(() => {
      const nextTheme = currentTheme();
      if (nextTheme === theme) return;
      theme = nextTheme;
      instance.setStyle(buildVectorMapStyle({ origin, basePath, theme: nextTheme, shareAuth }));
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['class'],
    });
  }
  return () => {
    resizeObserver?.disconnect();
    themeObserver?.disconnect();
  };
}
