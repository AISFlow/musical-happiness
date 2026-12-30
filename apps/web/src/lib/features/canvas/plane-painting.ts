/**
 * Paints the elements of a canvas that are not made (canvas-window.svelte.ts) onto one surface,
 * where they lie and in their colors: their outlines, their words and what a card tells of
 * itself, close to what they look like made. How a page begins and who wrote a paper only a
 * made reference tells. Looked at from far off, the words, the heads and the dashes, smaller
 * than a dot, are left out.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { Boxes } from '$lib/logic/canvas-arrange.ts';
import type { Items } from '$lib/logic/canvas-items.ts';
import { arrowsOf, shapePath } from '$lib/logic/canvas-paths.ts';
import { wrapped } from '$lib/logic/canvas-svg.ts';
import type { Box, Point, Viewport } from '$lib/logic/viewport.ts';
import type { Card } from '$lib/logic/wire.ts';

import { LABEL, labelOf, stacked } from './canvas-window.ts';
import { paintFoot, type CardFoot } from './card-foot.ts';
import {
  nameOfTarget,
  type CanvasFlowEdge,
  type CanvasFlowNode,
  type CardFlowNode,
} from './flow-nodes.ts';
import type { Font } from './plane-surface.svelte.ts';
import { colorOfItem, type ScreenPaint } from './tints.ts';

/** From how near words and dashes are painted. */
const DETAIL_FROM = 0.3;
/** How far past its two ends a line may bend, or its words reach. */
const BEND = LABEL.width / 2;
/** The longest line painted in dashes: along the whole plane they take longer than all the rest. */
const DASHED_TO = 1500;

export interface Look {
  /** What the screen shows of the plane, and how near. */
  readonly sight: Box;
  readonly zoom: number;
  readonly paint: ScreenPaint;
  readonly font: Font;
  /** What the row under the title of a card says. */
  readonly footOf: (card: Card) => CardFoot;
  /** The title of the reference of a name, once it is known. */
  readonly titleOf: (id: string) => string | undefined;
}

type LineData = NonNullable<CanvasFlowEdge['data']>;
type ItemNode = Exclude<CanvasFlowNode, CardFlowNode>;

/** The words of an element in lines, kept while the element is what it was. */
const linesOf = new WeakMap<object, { words: string; lines: string[] }>();
function brokenLines(of: object, words: string, width: number, most: number): string[] {
  const kept = linesOf.get(of);
  if (kept?.words === words) return kept.lines;
  const lines = wrapped(words, width, 14, most);
  linesOf.set(of, { words, lines });
  return lines;
}

function paintWords(
  on: CanvasRenderingContext2D,
  lines: readonly string[],
  at: Point,
  leading: number,
): void {
  lines.forEach((line, index) => {
    on.fillText(line, at.x, at.y + index * leading);
  });
}

function paintItem(
  on: CanvasRenderingContext2D,
  node: ItemNode,
  { paint, font, zoom, titleOf }: Look,
): void {
  const { item } = node.data;
  const { x, y, width, height } = item;
  const color = colorOfItem(item);
  on.save();
  on.translate(x, y);
  const outline = new Path2D(
    item.kind === 'shape' ? shapePath(item.shape, width, height) : undefined,
  );
  const corner = { sticky: 4, frame: 10, reference: 8, shape: 0 }[item.kind];
  if (corner > 0) outline.roundRect(0, 0, width, height, corner);
  on.fillStyle = item.kind === 'reference' ? paint.card : paint.tints[color];
  if (item.kind === 'frame') on.globalAlpha = 0.3;
  on.fill(outline);
  on.globalAlpha = 1;
  on.strokeStyle = node.selected
    ? paint.chosen
    : item.kind === 'reference'
      ? paint.border
      : paint.inks[color];
  on.lineWidth = item.kind === 'frame' || item.kind === 'shape' ? 1.5 : 1;
  on.stroke(outline);
  if (zoom >= DETAIL_FROM) {
    on.clip(outline);
    if (item.kind === 'reference') {
      on.fillStyle = paint.ring;
      on.fillRect(0, 0, 4, height);
      on.fillStyle = paint.muted;
      on.font = `12px ${font.family}`;
      // Beside the icon a made one has there.
      on.fillText(nameOfTarget(item.targetKind), 35, 25);
    }
    on.fillStyle = paint.foreground;
    on.font = `${item.kind === 'frame' ? '600 16px' : '14px'} ${font.family}`;
    const most = Math.max(1, Math.floor((height - 24) / 20));
    if (item.kind === 'frame') {
      const { slide } = node.data as { slide: number };
      paintWords(on, [`#${String(slide)}  ${item.title}`], { x: 18, y: 25 }, 22);
    } else if (item.kind === 'shape') {
      const lines = brokenLines(item, item.label, width * 0.8, most);
      on.textAlign = 'center';
      const top = height / 2 - (lines.length * 20) / 2 + 15;
      paintWords(on, lines, { x: width / 2, y: top }, 20);
    } else if (item.kind === 'reference') {
      on.font = `600 14px ${font.family}`;
      const title = titleOf(node.id) ?? m.canvas_reference_loading();
      paintWords(on, brokenLines(item, title, width - 30, 2), { x: 16, y: 48 }, 19);
    } else {
      paintWords(on, brokenLines(item, item.text, width - 24, most), { x: 13, y: 28 }, 20);
    }
  }
  on.restore();
}

/** Cards that are all selected or none of them, as one outline: thousands of them are painted in a frame. */
function paintCards(
  on: CanvasRenderingContext2D,
  cards: readonly CardFlowNode[],
  { paint, zoom }: Look,
): void {
  const isChosen = cards[0]?.selected ?? false;
  on.beginPath();
  for (const { position, width = 0, height = 0 } of cards) {
    if (zoom < DETAIL_FROM) on.rect(position.x, position.y, width, height);
    else on.roundRect(position.x + 0.5, position.y + 0.5, width - 1, height - 1, 8);
  }
  on.fillStyle = paint.card;
  on.fill();
  on.strokeStyle = isChosen ? paint.chosen : paint.border;
  on.lineWidth = isChosen ? 2 : 1;
  on.stroke();
}

/** What a card says, painted with it: the next may lie over it. */
function paintCardWords(
  on: CanvasRenderingContext2D,
  { position, data, width = 0, height = 0 }: CardFlowNode,
  { paint, font, footOf }: Look,
): void {
  const { title, fields } = data.card;
  const words = `${fields.icon ? `${fields.icon} ` : ''}${title || m['KanbanCard.untitled']()}`;
  const lines = brokenLines(data.card, words, width - 22, 2);
  on.font = `500 14px ${font.family}`;
  on.fillStyle = paint.foreground;
  paintWords(on, lines, { x: position.x + 11, y: position.y + 21 }, 17);
  const at = { x: position.x + 11, y: position.y + height - 28 };
  paintFoot(on, footOf(data.card), at, width - 22, paint, font);
}

/** The elements but the frames, each over those that lie under it. */
function paintStacked(
  on: CanvasRenderingContext2D,
  nodes: readonly CanvasFlowNode[],
  look: Look,
): void {
  let alike: CardFlowNode[] = [];
  const flush = (): void => {
    if (alike.length > 0) paintCards(on, alike, look);
    alike = [];
  };
  for (const node of stacked(nodes)) {
    if (node.type !== 'card') {
      flush();
      paintItem(on, node, look);
    } else if (look.zoom < DETAIL_FROM) {
      // From far off there are no words that another card would have to cover.
      if (alike[0]?.selected !== node.selected) flush();
      alike.push(node);
    } else {
      paintCards(on, [node], look);
      paintCardWords(on, node, look);
    }
  }
  flush();
}

/** The head of an arrow that ends at `tip`, come from `from`. */
function addHead(on: CanvasRenderingContext2D, tip: Point, from: Point): void {
  const turn = Math.atan2(tip.y - from.y, tip.x - from.x);
  const at = (along: number, aside: number) =>
    [
      tip.x + along * Math.cos(turn) - aside * Math.sin(turn),
      tip.y + along * Math.sin(turn) + aside * Math.cos(turn),
    ] as const;
  on.moveTo(...at(1.4, 0));
  on.lineTo(...at(-12.6, 7));
  on.lineTo(...at(-12.6, -7));
  on.closePath();
}

/** The lines that look the same all at once: those of the relations are one stroke. */
function paintLines(
  on: CanvasRenderingContext2D,
  lines: readonly CanvasFlowEdge[],
  { paint, zoom }: Look,
): void {
  const isNear = zoom >= DETAIL_FROM;
  const alike = new Map<string, LineData[]>();
  for (const { data, selected } of lines) {
    if (!data) continue;
    const { edge, curve } = data;
    const [s, , , t] = curve.points;
    const isShort = Math.hypot(t.x - s.x, t.y - s.y) <= DASHED_TO;
    const dashes = edge && !edge.dashed ? 'none' : isNear && isShort ? 'dashed' : 'pale';
    const color = selected ? paint.chosen : edge?.color ? paint.inks[edge.color] : paint.muted;
    const look = `${color} ${dashes} ${edge ? 'drawn' : ''}`;
    const some = alike.get(look);
    if (some) some.push(data);
    else alike.set(look, [data]);
  }
  for (const [look, some] of alike) {
    const [color = '', dashes, isDrawn] = look.split(' ');
    on.save();
    on.strokeStyle = color;
    on.fillStyle = color;
    on.lineWidth = isDrawn ? 2 : 1.25;
    if (dashes === 'dashed') on.setLineDash([6, 5]);
    else if (dashes === 'pale') on.globalAlpha = 0.6;
    on.beginPath();
    for (const { curve } of some) {
      const [s, a, b, t] = curve.points;
      on.moveTo(s.x, s.y);
      on.bezierCurveTo(a.x, a.y, b.x, b.y, t.x, t.y);
    }
    on.stroke();
    if (isNear) {
      on.beginPath();
      for (const { curve, edge } of some) {
        const [s, a, b, t] = curve.points;
        const heads = edge ? arrowsOf(edge) : { start: false, end: true };
        if (heads.start) addHead(on, s, a);
        if (heads.end) addHead(on, t, b);
      }
      on.fill();
    }
    on.restore();
  }
}

/** The words of the drawn arrows, each in the middle of its line and over all lines. */
function paintLabels(
  on: CanvasRenderingContext2D,
  lines: readonly CanvasFlowEdge[],
  { paint, font }: Look,
): void {
  on.font = `${String(LABEL.size)}px ${font.family}`;
  on.textAlign = 'center';
  for (const { data } of lines) {
    const label = data && labelOf(data.edge, data.curve);
    if (!label) continue;
    const { x, y, width, height } = label.box;
    on.fillStyle = paint.background;
    on.beginPath();
    on.roundRect(x, y, width, height, 6);
    on.fill();
    on.fillStyle = paint.foreground;
    paintWords(on, label.lines, { x: x + width / 2, y: y + LABEL.above + 13 }, LABEL.leading);
  }
  on.textAlign = 'start';
}

/** Paints what is in sight of `nodes` and `edges` and not made, frames under lines under the rest. */
export function paintPlane(
  on: CanvasRenderingContext2D,
  nodes: readonly CanvasFlowNode[],
  edges: readonly CanvasFlowEdge[],
  isMade: (id: string) => boolean,
  look: Look,
): void {
  const { sight } = look;
  const frames: ItemNode[] = [];
  const others: CanvasFlowNode[] = [];
  for (const node of nodes) {
    const { x, y } = node.position;
    if (x > sight.maxX || y > sight.maxY) continue;
    if (x + (node.width ?? 0) < sight.minX || y + (node.height ?? 0) < sight.minY) continue;
    if (isMade(node.id)) continue;
    if (node.type === 'frame') frames.push(node);
    else others.push(node);
  }
  const lines = edges.filter(({ source, target, data }) => {
    if (!data) return false;
    const [s, , , t] = data.curve.points;
    return (
      Math.min(s.x, t.x) - BEND <= sight.maxX &&
      Math.max(s.x, t.x) + BEND >= sight.minX &&
      Math.min(s.y, t.y) - BEND <= sight.maxY &&
      Math.max(s.y, t.y) + BEND >= sight.minY &&
      !(isMade(source) && isMade(target))
    );
  });
  for (const node of frames) paintItem(on, node, look);
  paintLines(on, lines, look);
  if (look.zoom >= DETAIL_FROM) paintLabels(on, lines, look);
  paintStacked(on, others, look);
}

/** Where the map of a canvas shows the plane: all of `boxes` and what is in `sight`, in the middle. */
export function mapView(all: Box | undefined, sight: Box, width: number, height: number): Viewport {
  const minX = Math.min(all?.minX ?? sight.minX, sight.minX);
  const minY = Math.min(all?.minY ?? sight.minY, sight.minY);
  const across = Math.max(all?.maxX ?? sight.maxX, sight.maxX) - minX;
  const down = Math.max(all?.maxY ?? sight.maxY, sight.maxY) - minY;
  // A little room is left on every side.
  const zoom = Math.min(width / (across || 1), height / (down || 1)) / 1.05;
  return {
    x: width / 2 - (minX + across / 2) * zoom,
    y: height / 2 - (minY + down / 2) * zoom,
    zoom,
  };
}

/** Paints every element as a plain rectangle of its color: the map of the canvas. */
export function paintMap(
  on: CanvasRenderingContext2D,
  boxes: Boxes,
  items: Items,
  paint: ScreenPaint,
): void {
  on.beginPath();
  for (const [id, { x, y, width, height }] of boxes) {
    if (!items[id]) on.rect(x, y, width, height);
  }
  on.fillStyle = paint.muted;
  on.fill();
  for (const item of Object.values(items)) {
    // What a frame holds is seen through it.
    on.globalAlpha = item.kind === 'frame' ? 0.45 : 1;
    on.fillStyle = paint.tints[colorOfItem(item)];
    on.fillRect(item.x, item.y, item.width, item.height);
  }
  on.globalAlpha = 1;
}
