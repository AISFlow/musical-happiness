/**
 * Where on the vector map a pin is in clear view: off the edges, and above the buttons over the
 * map or beside them. One reckoning (`clearInsets`) says how much room a fit leaves, whether a
 * pin is in clear view, and where one that is not is brought, so that the three agree on a map
 * of any height: the trip's over its timeline is 176 px on a phone.
 */
import type * as maplibregl from 'maplibre-gl';

import type { VectorMapPin } from './types.ts';

/** The boxes a pin's place is reckoned from: the map's, and that of the buttons over it. */
export interface MapBoxes {
  host: HTMLElement | undefined;
  tools: HTMLElement | undefined;
}

interface Insets {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

/** How near each edge of the map a pin in clear view stands, in pixels. */
const INSETS: Insets = { top: 48, right: 48, bottom: 56, left: 48 };
/** How near the buttons its middle comes, and the top edge of a low map: half a pin, and a gap. */
const NEAREST = 20;
/** The height the pins are given before the room at the top edge gives way. */
const PINS_HEIGHT = 56;
/** What a fit leaves more than that: a pin at the edge of what was fitted is in clear view. */
const FIT_SLACK = 8;

/** The room kept free along each edge, and above the buttons where a pin fits there at all. */
function clearInsets({ host, tools }: MapBoxes): Insets {
  const height = host?.clientHeight ?? 0;
  if (height <= 0) return INSETS;
  const under = tools?.offsetWidth ? height - tools.offsetTop + NEAREST : 0;
  const bottom = under < height - NEAREST ? Math.max(INSETS.bottom, under) : INSETS.bottom;
  const top = Math.min(INSETS.top, Math.max(NEAREST, height - bottom - PINS_HEIGHT));
  return { ...INSETS, top, bottom };
}

/** The room a fit leaves along each edge of the map. */
export function fitPadding(boxes: MapBoxes): Insets {
  const { top, right, bottom, left } = clearInsets(boxes);
  const height = boxes.host?.clientHeight ?? 0;
  const slack = height > 0 ? Math.min(FIT_SLACK, (height - top - bottom) / 4) : FIT_SLACK;
  return {
    top: top + slack,
    right: right + FIT_SLACK,
    bottom: bottom + slack,
    left: left + FIT_SLACK,
  };
}

/** Fits the map to `bounds`, over a moment unless `immediate`: one place is gone to instead. */
export function fitContent(
  instance: maplibregl.Map,
  bounds: [[number, number], [number, number]] | undefined,
  boxes: MapBoxes,
  immediate: boolean,
): void {
  if (!bounds) return;
  const [[minLng, minLat], [maxLng, maxLat]] = bounds;
  const duration = immediate ? 0 : 250;
  if (Math.abs(maxLng - minLng) < 1e-4 && Math.abs(maxLat - minLat) < 1e-4) {
    const offset = clearOffset(boxes);
    instance.easeTo({ center: [minLng, minLat], zoom: 13, offset, duration });
    return;
  }
  instance.fitBounds(bounds, { padding: fitPadding(boxes), maxZoom: 15, duration });
}

/** Whether the map's box has a size: MapLibre takes 400 for a width of none and 300 for a height. */
const sized = (boxes: MapBoxes): boolean =>
  (boxes.host?.clientWidth ?? 0) > 0 && (boxes.host?.clientHeight ?? 0) > 0;

/**
 * Whether a fit is owed the map. MapLibre draws a map whose box has no size (in a pane that is
 * not shown) 400 by 300, and what was fitted to that is out of sight in the box that comes. So
 * a fit made while the map knows no size, or its box has none, is owed, and made again once the
 * map is told of one.
 */
export class FitOwed {
  /** The map was made in a box with a size, or last told of one. */
  #told: boolean;
  #owed = false;

  /** For a map made in `boxes`. */
  constructor(boxes: MapBoxes) {
    this.#told = sized(boxes);
  }

  /**
   * A fit is made in `boxes`: owed again unless the map knows a size and its box has one still
   * (a pane is put away, and shown, a moment before the map is told so).
   */
  fitted(boxes: MapBoxes): void {
    this.#owed = !(this.#told && sized(boxes));
  }

  /** The map was told the size of its box: whether a fit is owed it there. */
  resized(boxes: MapBoxes): boolean {
    this.#told = sized(boxes);
    return this.#told && this.#owed;
  }
}

/**
 * How far from the middle of the map a pin gone to is brought, to the middle of the clear room.
 * An offset, not the `padding` of a camera move: MapLibre keeps that one, and adds it to every
 * later fit.
 */
export function clearOffset(boxes: MapBoxes): [number, number] {
  const { top, right, bottom, left } = clearInsets(boxes);
  return boxes.host?.clientHeight ? [(left - right) / 2, (top - bottom) / 2] : [0, 0];
}

/** Whether a pin is in clear view; by the bounds alone where the map is not laid out. */
function inClearView(instance: maplibregl.Map, at: [number, number], boxes: MapBoxes): boolean {
  if (!instance.getBounds().contains(at)) return false;
  const [width, height] = [boxes.host?.clientWidth ?? 0, boxes.host?.clientHeight ?? 0];
  if (width <= 0 || height <= 0) return true;
  const { x, y } = instance.project(at);
  const { top, right, bottom, left } = clearInsets(boxes);
  if (x < left || x > width - right || y < top || y > height - INSETS.bottom) return false;
  return y <= height - bottom || x < (boxes.tools?.offsetLeft ?? 0) - NEAREST;
}

/**
 * The pin to go to of those selected (a card has one for each of its places): none while one
 * of them is in clear view, else the one nearest the middle, which is the one just pressed.
 */
export function pinToShow(
  instance: maplibregl.Map,
  pins: readonly VectorMapPin[],
  boxes: MapBoxes,
): [number, number] | undefined {
  const middle = [(boxes.host?.clientWidth ?? 0) / 2, (boxes.host?.clientHeight ?? 0) / 2] as const;
  let nearest: { at: [number, number]; far: number } | undefined;
  for (const pin of pins) {
    if (!pin.selected) continue;
    const at: [number, number] = [pin.lng, pin.lat];
    if (inClearView(instance, at, boxes)) return undefined;
    const { x, y } = instance.project(at);
    const far = Math.hypot(x - middle[0], y - middle[1]);
    if (!nearest || far < nearest.far) nearest = { at, far };
  }
  return nearest?.at;
}
