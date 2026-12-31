/**
 * DOM marker reconciliation, and ResizeObserver / theme MutationObserver lifecycle helpers
 * for `VectorMap.svelte`.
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
 * (`MutationObserver`), returning a deterministic disconnect callback. `onResize` is told once
 * the map knows the new size of its box.
 */
export function attachMapObservers(
  host: HTMLDivElement,
  instance: maplibregl.Map,
  origin: string,
  basePath: string,
  shareAuth: VectorBasemapConfig['shareAuth'],
  initialTheme: MapTheme,
  onResize: () => void,
): () => void {
  let theme = initialTheme;
  let resizeObserver: ResizeObserver | undefined;
  if (typeof ResizeObserver !== 'undefined') {
    resizeObserver = new ResizeObserver(() => {
      instance.resize();
      onResize();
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
