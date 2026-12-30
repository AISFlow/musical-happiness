/**
 * What of a canvas is near sight, held on to, under a point of it and within a rectangle, and
 * what is made next of what is to be: asked of where the elements lie, made or not.
 */
import { heldBy, type Boxes } from '$lib/logic/canvas-arrange.ts';
import type { Box, DrawnEdge } from '$lib/logic/canvas-items.ts';
import { isNearCurve } from '$lib/logic/canvas-paths.ts';
import { toPlane, type Box as Sight, type Point, type Viewport } from '$lib/logic/viewport.ts';

import type { CanvasFlowEdge, CanvasFlowNode } from './flow-nodes.ts';

/** How many elements are made in a frame, and how many are taken away. */
const MADE_AT_ONCE = 4;
const GONE_AT_ONCE = 12;
/** The strip of a frame it is moved by, on the plane. */
const FRAME_HEAD = 38;
/** How far from a drawn arrow the pointer is on it, in pixels of the screen. */
const LINE_REACH = 12;

/** The part of the plane a screen shows, and `room` of its size more on each side. */
export function sightOf(view: Viewport, width: number, height: number, room = 0): Sight {
  const from = toPlane(view, { x: -width * room, y: -height * room });
  const to = toPlane(view, { x: width * (1 + room), y: height * (1 + room) });
  return { minX: from.x, minY: from.y, maxX: to.x, maxY: to.y };
}

/** Whether `band` still reaches around `sight`, and not so far that most of it is out of sight. */
export function reaches(band: Sight, sight: Sight): boolean {
  return (
    band.minX <= sight.minX &&
    band.minY <= sight.minY &&
    band.maxX >= sight.maxX &&
    band.maxY >= sight.maxY &&
    band.maxX - band.minX <= 2 * (sight.maxX - sight.minX)
  );
}

/** The elements of which a part is in `sight`, from its middle outwards. */
export function nearIn({ minX, minY, maxX, maxY }: Sight, boxes: Boxes): string[] {
  const found: { id: string; far: number }[] = [];
  for (const [id, { x, y, width, height }] of boxes) {
    if (x > maxX || y > maxY || x + width < minX || y + height < minY) continue;
    const [dx, dy] = [2 * x + width - minX - maxX, 2 * y + height - minY - maxY];
    found.push({ id, far: Math.hypot(dx, dy) });
  }
  return found.sort((one, other) => one.far - other.far).map(({ id }) => id);
}

/** Those of `ids` the Tab key goes to from outside, and from `focused` either way. */
function besideFocus(ids: readonly string[], focused: string | undefined): (string | undefined)[] {
  const at = focused === undefined ? -1 : ids.indexOf(focused);
  return [ids[0], ids.at(-1), ...(at < 0 ? [] : [ids[at - 1], ids[at], ids[at + 1]])];
}

/** The elements to be made wherever they are: beside the `focused` one, `more`, and the ends of such lines. */
export function heldOn(
  ids: readonly string[],
  lines: readonly (readonly [string, DrawnEdge])[],
  focused: string | undefined,
  more: readonly (string | undefined)[],
): ReadonlySet<string | undefined> {
  const names = lines.map(([id]) => id);
  const held = new Set([...besideFocus(ids, focused), ...more]);
  const heldLines = new Set([...besideFocus(names, focused), ...more]);
  for (const [id, { from, to }] of lines) if (heldLines.has(id)) held.add(from).add(to);
  return held;
}

/** What is made after `made` on the way to `wanted`, `most` at most; the same where it is there. */
export function madeNext(
  made: ReadonlySet<string>,
  wanted: readonly string[],
  most: number,
): ReadonlySet<string> {
  const all = new Set(wanted);
  const gone = [...made].filter((id) => !all.has(id));
  const missing = wanted.filter((id) => !made.has(id));
  if (gone.length + missing.length === 0) return made;
  const next = new Set(made);
  for (const id of gone.slice(0, GONE_AT_ONCE)) next.delete(id);
  for (const id of missing.slice(0, MADE_AT_ONCE)) if (next.size < most) next.add(id);
  return next;
}

/**
 * What a press at `point` of the plane would find, the topmost first: the element there, a
 * frame only by its title, and where there is none an arrow drawn by hand.
 */
export function foundAt(
  { x, y }: Point,
  nodes: readonly CanvasFlowNode[],
  edges: readonly CanvasFlowEdge[],
  zoom: number,
): string[] {
  let top: CanvasFlowNode | undefined;
  const heads: string[] = [];
  for (const node of nodes) {
    const { position, width = 0, height = 0, zIndex = 0 } = node;
    const deep = node.type === 'frame' ? Math.min(height, FRAME_HEAD) : height;
    if (x < position.x || x > position.x + width) continue;
    if (y < position.y || y > position.y + deep) continue;
    if (node.type === 'frame') heads.unshift(node.id);
    else if (zIndex >= (top?.zIndex ?? 0)) top = node;
  }
  if (top) return [top.id];
  if (heads.length > 0) return heads;
  const line = edges.findLast(
    ({ data }) => data?.edge && isNearCurve(data.curve, { x, y }, LINE_REACH / zoom),
  );
  return line ? [line.id] : [];
}

/** What lies wholly within `area`, and the arrows drawn from any of it and to it. */
export function foundWithin(
  area: Box,
  boxes: Boxes,
  edges: readonly (readonly [string, DrawnEdge])[],
): ReadonlySet<string> {
  const inside = new Set(heldBy(area, boxes));
  const lines = edges.filter(([, { from, to }]) => inside.has(from) || inside.has(to));
  return new Set([...inside, ...lines.map(([id]) => id)]);
}
