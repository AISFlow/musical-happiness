/**
 * The canvas view of a board: its cards laid freely on a plane without
 * edges. Where each card lies is kept in the view (`canvasPositions`, card
 * by card), which the server holds to the bounds below
 * (crates/model/src/view_canvas.rs). Where the plane is looked at from is
 * the reader's, kept by their device (canvas-state.svelte.ts): the plane's
 * shift on the screen, within what a card at the edge of the plane needs at
 * the largest zoom, and its zoom as drawn.
 *
 * A card the view has no place for yet is drawn in a slot of a grid from the
 * origin, the slot of its place in the board's order: that place is drawn and
 * not stored, until the card is moved. A slot is the card's own, so that no
 * card jumps when another one is placed, moved, made, or hidden by a filter.
 */
import { CANVAS } from '$lib/api/contract-bounds.ts';
import { around, type Boxes } from '$lib/logic/canvas-arrange.ts';
import { ITEM_SIDE, type Box } from '$lib/logic/canvas-items.ts';
import { curveBetween } from '$lib/logic/canvas-paths.ts';
import { parseRelationValue, type Card, type PropertyTemplate } from '$lib/logic/wire.ts';
import {
  clampZoom,
  fitBox,
  panBy,
  type Point,
  type Viewport,
  type ZoomRange,
} from '$lib/logic/viewport.ts';

/** The most cards a view keeps a place for, and how far from the middle a place may be. */
export const CANVAS_POSITIONS_MAX = CANVAS.positionsMax;
export const CANVAS_COORDINATE_MAX = CANVAS.coordinateMax;
export const CANVAS_ZOOM: ZoomRange = { min: 0.1, max: 4 };
/** As a frame is shown to a room: the largest one there may be is whole on the smallest screen. */
export const SLIDE_ZOOM: ZoomRange = { min: 200 / ITEM_SIDE.max, max: CANVAS_ZOOM.max };
/**
 * How far the plane may be shifted on the screen (`Viewport.x`, `y`, in
 * pixels): to show a card at the edge of the plane at the largest zoom, and
 * as much again for the screen it is shown on, wider than any screen is.
 */
export const CANVAS_SHIFT_MAX = CANVAS_COORDINATE_MAX * (CANVAS_ZOOM.max + 1);

/** How large a card is drawn, on the plane. */
export const CARD_WIDTH = 220;
export const CARD_HEIGHT = 76;
/** The room between the cards of the grid. */
const GAP = 32;
const GRID_COLUMNS = 4;

export type Positions = Readonly<Record<string, Point>>;

/** The rectangle a card placed at `point` is drawn in. */
export function cardBox({ x, y }: Point): Box {
  return { x, y, width: CARD_WIDTH, height: CARD_HEIGHT };
}

function isCoordinate(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isFinite(value) &&
    value >= CANVAS.coordinateMin &&
    value <= CANVAS.coordinateMax
  );
}

/** A place as it may be stored: whole, finite and within bounds. */
export function placeOf(point: Point): Point {
  const within = (value: number) =>
    Math.round(Math.min(CANVAS.coordinateMax, Math.max(CANVAS.coordinateMin, value)));
  return { x: within(point.x), y: within(point.y) };
}

/** The places a view keeps, of what it stored; what is not a place is left out. */
export function storedPositions(stored: unknown): Record<string, Point> {
  if (typeof stored !== 'object' || stored === null || Array.isArray(stored)) return {};
  const places: Record<string, Point> = {};
  for (const [cardId, value] of Object.entries(stored as Record<string, unknown>)) {
    if (typeof value !== 'object' || value === null) continue;
    const { x, y } = value as Record<string, unknown>;
    if (isCoordinate(x) && isCoordinate(y)) places[cardId] = { x, y };
  }
  return places;
}

function isShift(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && Math.abs(value) <= CANVAS_SHIFT_MAX;
}

/** Where the plane was looked at from, as kept; none where what was kept says nothing that can be. */
export function storedViewport(stored: unknown): Viewport | undefined {
  if (typeof stored !== 'object' || stored === null) return undefined;
  const { x, y, zoom } = stored as Record<string, unknown>;
  if (!isShift(x) || !isShift(y) || typeof zoom !== 'number' || !Number.isFinite(zoom)) {
    return undefined;
  }
  return { x, y, zoom: clampZoom(zoom, CANVAS_ZOOM) };
}

/**
 * A viewport as it is kept: the shift to the whole pixel, within bounds, and
 * the zoom as it is drawn, so that a card far out on the plane is drawn again
 * where it was.
 */
export function viewportOf(view: Viewport): Viewport {
  const shift = (value: number) =>
    Math.round(Math.min(CANVAS_SHIFT_MAX, Math.max(-CANVAS_SHIFT_MAX, value)));
  return { x: shift(view.x), y: shift(view.y), zoom: clampZoom(view.zoom, CANVAS_ZOOM) };
}

/** The slot `index` of the grid of cards without a place: four to a row, from the origin. */
export function slotOf(index: number): Point {
  const column = index % GRID_COLUMNS;
  const row = Math.floor(index / GRID_COLUMNS);
  return { x: column * (CARD_WIDTH + GAP), y: row * (CARD_HEIGHT + GAP) };
}

/**
 * Where each card shown is drawn: at its place, or, where it has none, in
 * the slot of its place in `order`, the board's order of all its cards (a
 * card not in it after them all, in the order shown).
 */
export function layoutCards(
  cardIds: readonly string[],
  places: Positions,
  order: readonly string[] = cardIds,
): Map<string, Point> {
  const slots = new Map(order.map((id, index) => [id, index]));
  const laid = new Map<string, Point>();
  let after = order.length;
  for (const id of cardIds) {
    const place = places[id];
    if (place) {
      laid.set(id, place);
      continue;
    }
    let slot = slots.get(id);
    if (slot === undefined) {
      slot = after;
      after += 1;
    }
    laid.set(id, slotOf(slot));
  }
  return laid;
}

/**
 * The places to store: those stored now, with the ones written over them (a
 * card's place, or none: null takes its place away). Read at the time of
 * writing, so that a move another person made in the meantime to another
 * card is kept. Over the most a view keeps, the places written stay; of the
 * rest, places of cards no longer on the board go first.
 */
export function mergedPositions(
  stored: unknown,
  written: Readonly<Record<string, Point | null>>,
  cardIds: readonly string[],
): Record<string, Point> {
  const merged: Record<string, Point> = {};
  for (const [cardId, point] of Object.entries(storedPositions(stored))) {
    if (!Object.hasOwn(written, cardId)) merged[cardId] = point;
  }
  const placed: string[] = [];
  for (const [cardId, point] of Object.entries(written)) {
    if (!point) continue;
    merged[cardId] = placeOf(point);
    placed.push(cardId);
  }
  const ids = Object.keys(merged);
  if (ids.length <= CANVAS_POSITIONS_MAX) return merged;
  const onBoard = new Set(cardIds);
  const others = ids.filter((id) => !Object.hasOwn(written, id));
  const kept = [
    ...placed,
    ...others.filter((id) => onBoard.has(id)),
    ...others.filter((id) => !onBoard.has(id)),
  ];
  return Object.fromEntries(
    kept.slice(0, CANVAS_POSITIONS_MAX).flatMap((id) => {
      const point = merged[id];
      return point ? [[id, point]] : [];
    }),
  );
}

/** An arrow from one card to another: the card it waits for to the card that waits. */
export interface Arrow {
  readonly key: string;
  readonly from: string;
  readonly to: string;
  readonly path: string;
}

/**
 * The arrows of the card relations among the cards shown: from each card a
 * relation value names to the card that names it, once per pair. Each is a
 * curve from the side of the one to the facing side of the other.
 */
export function relationArrows(
  cards: readonly Card[],
  templates: readonly PropertyTemplate[],
  laid: ReadonlyMap<string, Point>,
): Arrow[] {
  const relations = templates.filter((template) => template.type === 'relation');
  const arrows = new Map<string, Arrow>();
  for (const card of cards) {
    const to = laid.get(card.id);
    if (!to) continue;
    for (const relation of relations) {
      for (const link of parseRelationValue(card.fields.properties[relation.id])) {
        const from = laid.get(link.card);
        const key = `${link.card}>${card.id}`;
        if (!from || link.card === card.id || arrows.has(key)) continue;
        arrows.set(key, {
          key,
          from: link.card,
          to: card.id,
          path: curveBetween(cardBox(from), cardBox(to)).path,
        });
      }
    }
  }
  return [...arrows.values()];
}

/** Room left between an element brought into sight and the edge of the screen. */
const SIGHT_MARGIN = 16;

/** `view` moved the least that shows all of `box`, or its start where it is larger; `view` where it does. */
export function inSight(view: Viewport, box: Box, width: number, height: number): Viewport {
  const along = (start: number, size: number, room: number): number => {
    if (start < SIGHT_MARGIN || size > room - 2 * SIGHT_MARGIN) return SIGHT_MARGIN - start;
    return Math.min(0, room - SIGHT_MARGIN - start - size);
  };
  const { x, y, zoom } = view;
  const dx = along(x + box.x * zoom, box.width * zoom, width);
  const dy = along(y + box.y * zoom, box.height * zoom, height);
  return dx === 0 && dy === 0 ? view : panBy(view, dx, dy);
}

/** The view in which the frame `box` fills a screen, `margin` around it and `below` it left for the tools. */
export function filledBy(
  box: Box,
  width: number,
  height: number,
  margin: number,
  below: number,
): Viewport {
  const across = Math.max(1, width - 2 * margin) / box.width;
  const down = Math.max(1, height - 2 * margin - below) / box.height;
  const zoom = clampZoom(Math.min(across, down), SLIDE_ZOOM);
  return {
    x: width / 2 - (box.x + box.width / 2) * zoom,
    y: (height - below) / 2 - (box.y + box.height / 2) * zoom,
    zoom,
  };
}

/** The view in which all of `boxes` are on a screen, `tools` of it kept clear above and below. */
export function allInSight(boxes: Boxes, width: number, height: number, tools: number): Viewport {
  const all = around(boxes.values());
  const box = all && {
    minX: all.x,
    minY: all.y,
    maxX: all.x + all.width,
    maxY: all.y + all.height,
  };
  return panBy(fitBox(box, width, height - 2 * tools, 24, CANVAS_ZOOM), 0, box ? tools : 0);
}
