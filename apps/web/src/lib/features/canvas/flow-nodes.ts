/**
 * The elements of a canvas as Svelte Flow draws them: a node for each card
 * and item, an edge for each relation between two cards and each drawn
 * arrow. A node that did not change stays the same object, so that dragging
 * one element draws that one again and no other.
 */
import type { Edge, Node, NodeHandle } from '@xyflow/svelte';
import { Position } from '@xyflow/svelte';

import { m } from '$lib/i18n/paraglide/messages.js';
import type { Boxes } from '$lib/logic/canvas-arrange.ts';
import type {
  Box,
  CanvasItem,
  DrawnEdge,
  FrameItem,
  Items,
  ReferenceItem,
  ReferenceTarget,
  ShapeItem,
  StickyItem,
} from '$lib/logic/canvas-items.ts';
import { curveBetween, type Curve } from '$lib/logic/canvas-paths.ts';
import type { Point } from '$lib/logic/viewport.ts';
import type { Card } from '$lib/logic/wire.ts';

import { cardBox, type Arrow } from './canvas.ts';

export type CardFlowNode = Node<{ card: Card }, 'card'>;
export type StickyFlowNode = Node<{ item: StickyItem }, 'sticky'>;
export type FrameFlowNode = Node<{ item: FrameItem; slide: number }, 'frame'>;
export type ShapeFlowNode = Node<{ item: ShapeItem }, 'shape'>;
export type ReferenceFlowNode = Node<{ item: ReferenceItem }, 'reference'>;
export type CanvasFlowNode =
  CardFlowNode | StickyFlowNode | FrameFlowNode | ShapeFlowNode | ReferenceFlowNode;

/** A line: of a relation where it has no `edge`. */
export type CanvasFlowEdge = Edge<{ curve: Curve; edge?: DrawnEdge | undefined }, 'line'>;

/** Frames lie under everything, notes over it; the rest one over another, the cards lowest. */
const LAYER = { frame: -1, card: 1, shape: 1, reference: 1, sticky: 2 } as const;
/** Above all of them: what is selected, but a frame, which would cover what lies in it. */
const SELECTED_LAYER = 3;
/** How large a handle is, which lies over the middle of a side. */
const HANDLE = 12;

/** The four places an arrow starts or ends at, known before anything is measured. */
function handlesOf(width: number, height: number): NodeHandle[] {
  const at = (id: Position, x: number, y: number): NodeHandle => ({
    id,
    type: 'source',
    position: id,
    x: x - HANDLE / 2,
    y: y - HANDLE / 2,
    width: HANDLE,
    height: HANDLE,
  });
  return [
    at(Position.Top, width / 2, 0),
    at(Position.Right, width, height / 2),
    at(Position.Bottom, width / 2, height),
    at(Position.Left, 0, height / 2),
  ];
}

export function nameOfTarget(kind: ReferenceTarget): string {
  return kind === 'wiki' ? m.canvas_reference_page() : m.canvas_reference_paper();
}

/** The element a reference is named by: only what is drawn there knows the title a reader sees. */
export const labelOfReference = (id: string) => `canvas-reference-${id}`;

/** What a node is called for a screen reader. */
export function nameOfItem(item: CanvasItem, slide = 0): string {
  switch (item.kind) {
    case 'sticky':
      return m.canvas_note_named({ text: item.text });
    case 'frame':
      return m.canvas_frame_named({ order: slide, title: item.title });
    case 'shape':
      return m.canvas_shape_named({ text: item.label });
    case 'reference':
      return m.canvas_reference_named({ title: nameOfTarget(item.targetKind) });
  }
}

/** What a line tells a screen reader: a drawn arrow what it joins; the one of a relation nothing. */
function saidOfEdge(edge: DrawnEdge | undefined, from: string, to: string, uid: string) {
  const said = edge
    ? {
        'aria-label': m.canvas_edge_named({ from, to, label: edge.label ?? '' }),
        'aria-describedby': `${uid}-item-hint`,
        'aria-roledescription': undefined,
      }
    : { 'aria-hidden': true, 'aria-label': undefined };
  return said as CanvasFlowEdge['domAttributes'];
}

/** What the reader does with the elements: changes them, or only looks on as they are presented. */
export interface Use {
  readonly writes: boolean;
  /**
   * Whether Tab goes to them. As an attribute of their own: Svelte Flow gives a node that was
   * once not `focusable` no place in the order of Tab again.
   */
  readonly reached: boolean;
}

/** What a node is made of: the same parts make the same node. */
type Parts = readonly [
  content: Card | CanvasItem,
  box: Box,
  selected: boolean,
  slide: number,
  use: Use,
];
type Made = Map<string, { parts: Parts; node: CanvasFlowNode }>;

function isSameParts(one: Parts, other: Parts): boolean {
  return one.every((part, index) => {
    if (index !== 1) return part === other[index];
    const [a, b] = [one[1], other[1]];
    return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height;
  });
}

/** The rectangle of every element drawn: a card's where it is laid, an item's own. */
export function boxesOf(laid: ReadonlyMap<string, Point>, items: Items): Boxes {
  const boxes = new Map<string, Box>(Object.entries(items));
  for (const [id, point] of laid) boxes.set(id, cardBox(point));
  return boxes;
}

export class FlowNodes {
  #made: Made = new Map();
  /** What the names of the hints begin with (CanvasView.svelte). */
  readonly #uid: string;

  constructor(uid: string) {
    this.#uid = uid;
  }

  /** A node for each card and item: the cards first, which the keys go through first. */
  nodes(
    cards: readonly Card[],
    laid: ReadonlyMap<string, Point>,
    items: Items,
    slides: readonly string[],
    isSelected: (id: string) => boolean,
    use: Use,
  ): CanvasFlowNode[] {
    const made: Made = new Map();
    const make = (id: string, content: Card | CanvasItem, box: Box, slide: number) => {
      const parts: Parts = [content, box, isSelected(id), slide, use];
      const was = this.#made.get(id);
      const isSame = was && isSameParts(was.parts, parts);
      made.set(id, isSame ? was : { parts, node: this.#node(id, parts) });
    };
    for (const card of cards) {
      const point = laid.get(card.id);
      if (point) make(card.id, card, cardBox(point), 0);
    }
    for (const [id, item] of Object.entries(items)) {
      if (!laid.has(id)) make(id, item, item, slides.indexOf(id) + 1);
    }
    this.#made = made;
    return [...made.values()].map(({ node }) => node);
  }

  /** An edge for each relation, and over them one for each drawn arrow, `boxes` between them. */
  edges(
    arrows: readonly Arrow[],
    drawn: readonly (readonly [string, DrawnEdge])[],
    boxes: Boxes,
    isSelected: (id: string) => boolean,
    use: Use,
  ): CanvasFlowEdge[] {
    const nameOf = (id: string) => this.#made.get(id)?.node.ariaLabel ?? '';
    const line = (id: string, source: string, target: string, edge?: DrawnEdge) => {
      const [from, to] = [boxes.get(source), boxes.get(target)];
      if (!from || !to) return [];
      const flowing: CanvasFlowEdge = {
        id,
        type: 'line',
        source,
        target,
        data: { curve: curveBetween(from, to), edge },
        selected: isSelected(id),
        selectable: edge !== undefined && use.writes,
        focusable: edge !== undefined,
        deletable: false,
        domAttributes: {
          'data-canvas-arrow': id,
          ...saidOfEdge(edge, nameOf(source), nameOf(target), this.#uid),
          ...(edge && { tabindex: use.reached && use.writes ? 0 : -1 }),
        },
      };
      return [flowing];
    };
    return [
      ...arrows.flatMap(({ key, from, to }) => line(key, from, to)),
      ...drawn.flatMap(([id, edge]) => line(id, edge.from, edge.to, edge)),
    ];
  }

  #node(id: string, [content, box, selected, slide, use]: Parts): CanvasFlowNode {
    const { x, y, width, height } = box;
    const tabindex = use.reached ? 0 : -1;
    const shared = {
      id,
      position: { x, y },
      width,
      height,
      // What a resize starts from: Svelte Flow measures nothing of its own here.
      measured: { width, height },
      selected,
      handles: handlesOf(width, height),
      deletable: false,
    };
    if (!('kind' in content)) {
      return {
        ...shared,
        type: 'card',
        data: { card: content },
        zIndex: selected ? SELECTED_LAYER : LAYER.card,
        ariaLabel: content.title || m['KanbanCard.untitled'](),
        domAttributes: {
          tabindex,
          'data-testid': 'canvas-card',
          'data-canvas-card': id,
          'aria-describedby': `${this.#uid}-card-hint`,
          'aria-roledescription': undefined,
        },
      };
    }
    const base = {
      ...shared,
      draggable: use.writes,
      zIndex: selected && content.kind !== 'frame' ? SELECTED_LAYER : LAYER[content.kind],
      ariaLabel: nameOfItem(content, slide),
      domAttributes: {
        tabindex,
        'data-testid': `canvas-${content.kind}`,
        'aria-labelledby': content.kind === 'reference' ? labelOfReference(id) : undefined,
        'aria-describedby': use.writes ? `${this.#uid}-item-hint` : undefined,
        'aria-roledescription': undefined,
      } as Node['domAttributes'],
    };
    switch (content.kind) {
      case 'sticky':
        return { ...base, type: 'sticky', data: { item: content } };
      case 'frame':
        // Its title is what it is moved by: the rest lets the plane under it be used.
        return {
          ...base,
          type: 'frame',
          data: { item: content, slide },
          style: 'pointer-events: none',
        };
      case 'shape':
        return { ...base, type: 'shape', data: { item: content } };
      case 'reference':
        return { ...base, type: 'reference', data: { item: content } };
    }
  }
}
