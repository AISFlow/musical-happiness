/**
 * The elements of a canvas as Svelte Flow draws them: a node for each card
 * and item, an edge for each relation between two cards and each drawn
 * arrow. A node or an edge that did not change stays the same object, so that
 * dragging one element draws that one and its arrows again and no other, and
 * selecting one draws that one: Svelte Flow asks whether it is the same object.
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

/**
 * What an element is made of: where it lies, or the two places a line goes between, and the
 * rest. The same parts make the same element. The boxes are made anew each time, and are the
 * same where they lie the same.
 */
interface Parts<Places extends readonly Box[], Rest extends readonly unknown[]> {
  readonly boxes: Places;
  readonly rest: Rest;
}
type NodeParts = Parts<
  readonly [Box],
  readonly [content: Card | CanvasItem, selected: boolean, slide: number, use: Use]
>;
type LineParts = Parts<
  readonly [from: Box, to: Box],
  readonly [edge: DrawnEdge | undefined, selected: boolean, use: Use, from: string, to: string]
>;

function isSameBox(one: Box, other: Box | undefined): boolean {
  return (
    one.x === other?.x &&
    one.y === other.y &&
    one.width === other.width &&
    one.height === other.height
  );
}

function isSame(
  one: Parts<readonly Box[], readonly unknown[]>,
  other: Parts<readonly Box[], readonly unknown[]>,
): boolean {
  return (
    one.rest.every((part, index) => part === other.rest[index]) &&
    one.boxes.every((box, index) => isSameBox(box, other.boxes[index]))
  );
}

/** The elements made last, and the parts of each. */
type MadeNodes = Map<string, { readonly parts: NodeParts; readonly element: CanvasFlowNode }>;
type MadeLines = Map<string, { readonly parts: LineParts; readonly element: CanvasFlowEdge }>;

/** The rectangle of every element drawn: a card's where it is laid, an item's own. */
export function boxesOf(laid: ReadonlyMap<string, Point>, items: Items): Boxes {
  const boxes = new Map<string, Box>(Object.entries(items));
  for (const [id, point] of laid) boxes.set(id, cardBox(point));
  return boxes;
}

export class FlowNodes {
  #made: MadeNodes = new Map();
  #lines: MadeLines = new Map();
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
    const made: MadeNodes = new Map();
    const order = new Map(slides.map((id, index) => [id, index + 1]));
    const make = (id: string, content: Card | CanvasItem, box: Box, slide: number) => {
      const parts: NodeParts = { boxes: [box], rest: [content, isSelected(id), slide, use] };
      const was = this.#made.get(id);
      made.set(
        id,
        was && isSame(was.parts, parts) ? was : { parts, element: this.#node(id, box, parts.rest) },
      );
    };
    for (const card of cards) {
      const point = laid.get(card.id);
      if (point) make(card.id, card, cardBox(point), 0);
    }
    for (const [id, item] of Object.entries(items)) {
      if (!laid.has(id)) make(id, item, item, order.get(id) ?? 0);
    }
    this.#made = made;
    return [...made.values()].map(({ element }) => element);
  }

  /** An edge for each relation, and over them one for each drawn arrow, `boxes` between them. */
  edges(
    arrows: readonly Arrow[],
    drawn: readonly (readonly [string, DrawnEdge])[],
    boxes: Boxes,
    isSelected: (id: string) => boolean,
    use: Use,
  ): CanvasFlowEdge[] {
    const lines: MadeLines = new Map();
    const nameOf = (id: string) => this.#made.get(id)?.element.ariaLabel ?? '';
    const make = (id: string, source: string, target: string, edge?: DrawnEdge) => {
      const [from, to] = [boxes.get(source), boxes.get(target)];
      if (!from || !to) return;
      const parts: LineParts = {
        boxes: [from, to],
        // The line of a relation is told to nobody, and so has no use for the names.
        rest: [edge, isSelected(id), use, edge ? nameOf(source) : '', edge ? nameOf(target) : ''],
      };
      const was = this.#lines.get(id);
      const isKept = was && isSame(was.parts, parts);
      lines.set(id, isKept ? was : { parts, element: this.#line(id, source, target, parts) });
    };
    for (const { key, from, to } of arrows) make(key, from, to);
    for (const [id, edge] of drawn) make(id, edge.from, edge.to, edge);
    this.#lines = lines;
    return [...lines.values()].map(({ element }) => element);
  }

  #line(id: string, source: string, target: string, { boxes, rest }: LineParts): CanvasFlowEdge {
    const [from, to] = boxes;
    const [edge, selected, use, fromName, toName] = rest;
    return {
      id,
      type: 'line',
      source,
      target,
      data: { curve: curveBetween(from, to), edge },
      selected,
      selectable: edge !== undefined && use.writes,
      focusable: edge !== undefined,
      deletable: false,
      domAttributes: {
        'data-canvas-arrow': id,
        ...saidOfEdge(edge, fromName, toName, this.#uid),
        ...(edge && { tabindex: use.reached && use.writes ? 0 : -1 }),
      },
    };
  }

  #node(id: string, box: Box, [content, selected, slide, use]: NodeParts['rest']): CanvasFlowNode {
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
