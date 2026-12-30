/**
 * What of a canvas is near sight, held on to, under a point of it and within a rectangle, and
 * what is made next of what is to be: asked of where the elements lie, made or not.
 */
import type { Boxes } from '$lib/logic/canvas-arrange.ts';
import type { Box, DrawnEdge } from '$lib/logic/canvas-items.ts';
import { isNearCurve, type Curve } from '$lib/logic/canvas-paths.ts';
import { widthOfWords, wrapped } from '$lib/logic/canvas-svg.ts';
import { toPlane, type Box as Sight, type Point, type Viewport } from '$lib/logic/viewport.ts';

import type { CanvasFlowEdge, CanvasFlowNode } from './flow-nodes.ts';

/** How many elements are made in a frame, and how many are taken away. */
const MADE_AT_ONCE = 4;
const GONE_AT_ONCE = 12;
/** The strip of a frame it is moved by, on the plane. */
const FRAME_HEAD = 38;
/** How far from a drawn arrow the pointer is on it, in pixels of the screen. */
const LINE_REACH = 12;
/** The most elements made because they lie over one that is. */
const MOST_OVER = 8;
/** The words of an arrow, as wide as they may be and as high as a line of them (EdgeLine.svelte). */
export const LABEL = { width: 220, size: 13, leading: 18, aside: 8, above: 2 } as const;

/** The part of the plane a screen shows, and `room` of its size more on each side. */
export function sightOf(view: Viewport, width: number, height: number, room = 0): Sight {
  const from = toPlane(view, { x: -width * room, y: -height * room });
  const to = toPlane(view, { x: width * (1 + room), y: height * (1 + room) });
  return { minX: from.x, minY: from.y, maxX: to.x, maxY: to.y };
}

/** Whether `band` still reaches around `sight`, and not much farther, as it does once the plane is zoomed in. */
export function reaches(band: Sight, sight: Sight): boolean {
  return (
    band.minX <= sight.minX &&
    band.minY <= sight.minY &&
    band.maxX >= sight.maxX &&
    band.maxY >= sight.maxY &&
    band.maxX - band.minX <= 1.25 * (sight.maxX - sight.minX) &&
    band.maxY - band.minY <= 1.25 * (sight.maxY - sight.minY)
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

const boxOf = ({ position, width = 0, height = 0 }: CanvasFlowNode): Box => ({
  ...position,
  width,
  height,
});
const holds = ({ x, y, width, height }: Box, point: Point): boolean =>
  point.x >= x && point.x <= x + width && point.y >= y && point.y <= y + height;
const overlap = (one: Box, other: Box): boolean =>
  one.x < other.x + other.width &&
  other.x < one.x + one.width &&
  one.y < other.y + other.height &&
  other.y < one.y + one.height;

/** `nodes` as they lie over one another, the lowest first. */
export const stacked = <Node extends CanvasFlowNode>(nodes: readonly Node[]): Node[] =>
  nodes.toSorted((one, other) => (one.zIndex ?? 0) - (other.zIndex ?? 0));

/**
 * `held` with the elements that lie over one of them, and over those in turn: they are made as
 * well, as what is painted is painted under all that is made. A frame lies under both.
 */
export function withOver<Id extends string | undefined>(
  held: ReadonlySet<Id | string>,
  nodes: readonly CanvasFlowNode[],
): ReadonlySet<Id | string> {
  const under: Box[] = [];
  const over: string[] = [];
  for (const node of stacked(nodes.filter(({ type }) => type !== 'frame'))) {
    const box = boxOf(node);
    const isHeld = held.has(node.id);
    if (!isHeld && !under.some((one) => overlap(one, box))) continue;
    under.push(box);
    if (!isHeld && over.push(node.id) === MOST_OVER) break;
  }
  return new Set([...held, ...over]);
}

/** The first of `near`, and what of it lies over one of them: `most` at most. */
export function nearestOf(
  near: readonly string[],
  most: number,
  nodes: readonly CanvasFlowNode[],
): readonly string[] {
  const all = new Set(near);
  const first = new Set(near.slice(0, most - MOST_OVER));
  return [
    ...withOver(
      first,
      nodes.filter(({ id }) => all.has(id)),
    ),
  ];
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

/** The words of each arrow in lines, and how wide the longest is: read once. */
const written = new WeakMap<DrawnEdge, { lines: string[]; width: number }>();

function writtenOn(edge: DrawnEdge, label: string): { lines: string[]; width: number } {
  let words = written.get(edge);
  if (!words) {
    const { size, aside } = LABEL;
    const lines = wrapped(label, LABEL.width - 2 * aside, size, Infinity);
    const wide = Math.max(...lines.map((line) => widthOfWords(line, size)));
    words = { lines, width: Math.min(LABEL.width, wide + 2 * aside) };
    written.set(edge, words);
  }
  return words;
}

/** The words of an arrow in lines, and where they lie: in the middle of it. */
export function labelOf(
  edge: DrawnEdge | undefined,
  { middle }: Curve,
): { lines: string[]; box: Box } | undefined {
  if (!edge?.label) return undefined;
  const { lines, width } = writtenOn(edge, edge.label);
  const height = lines.length * LABEL.leading + 2 * LABEL.above;
  return { lines, box: { x: middle.x - width / 2, y: middle.y - height / 2, width, height } };
}

/**
 * What a press at `point` of the plane would find, the topmost first: the element there, a
 * frame only by its title, and where there is none an arrow drawn by hand, by its words
 * before any other.
 */
export function foundAt(
  point: Point,
  nodes: readonly CanvasFlowNode[],
  edges: readonly CanvasFlowEdge[],
  zoom: number,
): readonly string[] {
  let top: CanvasFlowNode | undefined;
  const heads: string[] = [];
  for (const node of nodes) {
    const box = boxOf(node);
    const height = node.type === 'frame' ? Math.min(box.height, FRAME_HEAD) : box.height;
    if (!holds({ ...box, height }, point)) continue;
    if (node.type === 'frame') heads.unshift(node.id);
    else if ((node.zIndex ?? 0) >= (top?.zIndex ?? 0)) top = node;
  }
  if (top) return [top.id];
  const line =
    edges.findLast(({ data }) => {
      const label = data && labelOf(data.edge, data.curve);
      return label && holds(label.box, point);
    }) ??
    (heads.length > 0
      ? undefined
      : edges.findLast(
          ({ data }) => data?.edge && isNearCurve(data.curve, point, LINE_REACH / zoom),
        ));
  return line ? [line.id] : heads;
}

/**
 * The same where the element or the arrow `made` is made there and hit: that one, unless an
 * element that lies over it is painted, and so seen under it. Beside its box a made one is hit
 * by its handles, which nothing lies over.
 */
export function foundOver(
  made: string,
  point: Point,
  found: readonly string[],
  nodes: readonly CanvasFlowNode[],
): readonly string[] {
  const nodeOf = (id: string | undefined) => nodes.find((node) => node.id === id);
  const [top, under] = [nodeOf(found[0]), nodeOf(made)];
  if (!top || top.type === 'frame') return [made];
  return !under || holds(boxOf(under), point) ? found : [made];
}

/** What lies within `area` with any part of it, and the arrows drawn from any of it and to it. */
export function foundWithin(
  area: Box,
  boxes: Boxes,
  edges: readonly (readonly [string, DrawnEdge])[],
): ReadonlySet<string> {
  const inside = new Set([...boxes].filter(([, box]) => overlap(box, area)).map(([id]) => id));
  const lines = edges.filter(([, { from, to }]) => inside.has(from) || inside.has(to));
  return new Set([...inside, ...lines.map(([id]) => id)]);
}
