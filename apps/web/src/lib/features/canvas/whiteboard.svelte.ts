/**
 * What the reader does on a canvas: which elements are selected, which one is
 * being written in, and every change they make of what lies on it. The places
 * and members themselves are the view's (canvas-state.svelte.ts); Svelte Flow
 * draws them from here (`nodes`, `edges`) and tells what it did to them
 * (`nodesChanged`), and holds none of its own.
 *
 * A frame that is moved takes along what lies in it.
 */
import type { EdgeChangeset, NodeChangeset } from '@xyflow/svelte';
import { SvelteMap, SvelteSet } from 'svelte/reactivity';

import {
  aligned,
  boxesOnly,
  distributed,
  freeBox,
  heldBy,
  type Alignment,
  type Axis,
  type Boxes,
  type Places,
} from '$lib/logic/canvas-arrange.ts';
import {
  boxAsStored,
  CANVAS_EDGES_MAX,
  CANVAS_ITEMS_MAX,
  newEdgeName,
  newItemName,
  nextOrder,
  slidesOf,
  type Box,
  type CanvasColor,
  type CanvasItem,
  type DrawnEdge,
  type ItemChange,
  type ReferenceTarget,
  type ShapeKind,
} from '$lib/logic/canvas-items.ts';
import type { Point } from '$lib/logic/viewport.ts';
import type { Card } from '$lib/logic/wire.ts';

import type { Direction } from './auto-layout.ts';
import type { CanvasState } from './canvas-state.svelte.ts';
import { foundWithin } from './canvas-window.ts';
import type { CanvasEdit } from './canvas-writes.ts';
import {
  boxesOf,
  FlowNodes,
  type CanvasFlowEdge,
  type CanvasFlowNode,
  type Use,
} from './flow-nodes.ts';

/** The step of the grid elements are put on, and of an arrow key while they are. */
export const GRID = 24;
const KEY_STEP = 16;
/** Which way each arrow key moves an element. */
export const KEY_WAYS: Readonly<Record<string, Point>> = {
  ArrowLeft: { x: -1, y: 0 },
  ArrowRight: { x: 1, y: 0 },
  ArrowUp: { x: 0, y: -1 },
  ArrowDown: { x: 0, y: 1 },
};

/** How large each item is made. */
const SIZES = {
  sticky: { width: 200, height: 160 },
  frame: { width: 640, height: 400 },
  shape: { width: 180, height: 120 },
  reference: { width: 280, height: 150 },
} as const;

type ItemEdit = Record<string, ItemChange>;

export class Whiteboard {
  readonly canvas: CanvasState;
  readonly #cards: () => readonly Card[];
  /** A derived value of the view: the same one while nothing of it changes. */
  readonly #use: () => Use;
  readonly #flow: FlowNodes;
  /** The nodes and the drawn edges selected, by their names. */
  readonly selected = new SvelteSet<string>();
  /** The item or the drawn edge being written in. */
  editing = $state<string | undefined>();
  /** The words written in an element and refused, by its name: its field opens with them again. */
  readonly drafts = new SvelteMap<string, string>();
  /** Whether elements are put on a grid as they are moved. */
  snaps = $state(false);
  /** What the frames being moved take along, and how far from its frame each is. */
  #carried: { id: string; frame: string; dx: number; dy: number }[] | undefined;

  constructor(canvas: CanvasState, cards: () => readonly Card[], use: () => Use, uid: string) {
    this.canvas = canvas;
    this.#cards = cards;
    this.#use = use;
    this.#flow = new FlowNodes(uid);
  }

  /** The rectangle of every element drawn. */
  readonly boxes: Boxes = $derived.by(() => boxesOf(this.canvas.laid, this.canvas.items));

  /** The frames in the order they are shown. */
  readonly slides = $derived.by(() => slidesOf(this.canvas.items));

  readonly nodes: CanvasFlowNode[] = $derived.by(() =>
    this.#flow.nodes(
      this.#cards(),
      this.canvas.laid,
      this.canvas.items,
      this.slides.map(([id]) => id),
      (id) => this.selected.has(id),
      this.#use(),
    ),
  );

  readonly edges: CanvasFlowEdge[] = $derived.by(() =>
    this.#flow.edges(
      this.canvas.arrows,
      this.canvas.edges,
      this.boxes,
      (id) => this.selected.has(id),
      this.#use(),
    ),
  );

  /** The selected elements that lie somewhere: not the arrows. */
  readonly selectedBoxes: Boxes = $derived.by(() =>
    boxesOnly(this.boxes, (id) => this.selected.has(id)),
  );
  readonly selectedItems = $derived.by(() =>
    Object.entries(this.canvas.items).filter(([id]) => this.selected.has(id)),
  );
  readonly selectedEdges = $derived.by(() =>
    this.canvas.edges.filter(([id]) => this.selected.has(id)),
  );

  readonly full = $derived.by(() => Object.keys(this.canvas.items).length >= CANVAS_ITEMS_MAX);

  // ------------------------------------------------ what Svelte Flow did

  /** A drag begins: one before it may have gone without its end. */
  readonly dragBegan = (): void => {
    this.#carried = undefined;
  };

  /** What Svelte Flow did to the elements; what it selects is none of it where `selects` is not. */
  nodesChanged(changes: NodeChangeset, selects = true): void {
    const places: Places = {};
    const items: ItemEdit = {};
    let settled = false;
    for (const change of changes.toArray()) {
      if (change.type === 'select') {
        if (selects) this.#select(change.id, change.selected);
      } else if (change.type === 'position' && change.position) {
        places[change.id] = change.position;
        settled ||= change.dragging === false;
      } else if (change.type === 'dimensions' && change.resizing !== undefined) {
        const { dimensions, resizing } = change;
        if (dimensions) items[change.id] = { ...dimensions };
        // The size settles where the last step of it left the item, its corner too.
        const item = this.canvas.items[change.id];
        if (!resizing && item) items[change.id] = boxAsStored({ ...item, ...dimensions });
        settled ||= !resizing;
      }
    }
    if (!settled && Object.keys(places).length + Object.keys(items).length === 0) return;
    const edit = this.#moveEdit(places, items);
    if (settled) {
      this.#carried = undefined;
      this.canvas.arrange(edit);
    } else {
      this.canvas.show(edit);
    }
  }

  edgesChanged(changes: EdgeChangeset): void {
    for (const change of changes.toArray()) {
      if (change.type === 'select') this.#select(change.id, change.selected);
    }
  }

  #select(id: string, selected: boolean): void {
    if (selected) this.selected.add(id);
    else this.selected.delete(id);
  }

  toggle(id: string): void {
    this.#select(id, !this.selected.has(id));
  }

  selectOnly(ids: Iterable<string>): void {
    this.selected.clear();
    for (const id of ids) this.selected.add(id);
  }

  /** Selects what `area` touches, and the arrows drawn from it and to it. */
  selectWithin(area: Box): void {
    const ids = foundWithin(area, this.boxes, this.canvas.edges);
    for (const id of [...this.selected]) if (!ids.has(id)) this.selected.delete(id);
    for (const id of ids) this.selected.add(id);
  }

  // ------------------------------------------------ moves

  /** What the frames among `places` take along, told once: as they begin to move. */
  #carriedBy(places: Places, items: ItemEdit) {
    const moved = Object.keys(places);
    // Nothing moves yet where elements were only selected or sized.
    if (moved.length === 0) return [];
    this.#carried ??= moved.flatMap((frame) => {
      const box = this.boxes.get(frame);
      if (!box || this.canvas.items[frame]?.kind !== 'frame' || items[frame]) return [];
      return heldBy(box, this.boxes)
        .filter((id) => !Object.hasOwn(places, id))
        .map((id) => {
          const held = this.boxes.get(id) ?? box;
          return { id, frame, dx: held.x - box.x, dy: held.y - box.y };
        });
    });
    return this.#carried;
  }

  /** `places` with what the frames among them take along, as an edit; `items` are changed besides. */
  #moveEdit(places: Places, items: ItemEdit = {}): CanvasEdit {
    const all: Places = { ...places };
    for (const { id, frame, dx, dy } of this.#carriedBy(places, items)) {
      const at = places[frame];
      if (at) all[id] = { x: at.x + dx, y: at.y + dy };
    }
    const cards: Places = {};
    const changed: ItemEdit = { ...items };
    for (const [id, point] of Object.entries(all)) {
      const item = this.canvas.items[id];
      if (this.canvas.laid.has(id)) cards[id] = point;
      else if (item) {
        const { x, y } = boxAsStored({ ...item, ...point });
        changed[id] = { ...changed[id], x, y };
      }
    }
    return { places: cards, items: changed };
  }

  /** Moves elements to `places` as one change of its own, what lies in a frame with it. */
  async #place(places: Places, description: string): Promise<void> {
    this.#carried = undefined;
    const edit = this.#moveEdit(places);
    this.#carried = undefined;
    await this.canvas.edit(edit, description);
  }

  /** Moves the element that has the focus, or all that are selected with it, by a step of the keys. */
  nudge(id: string, by: Point, far: boolean): void {
    const step = (this.snaps ? GRID : KEY_STEP) * (far ? 4 : 1);
    const ids = this.selected.has(id) ? [...this.selectedBoxes.keys()] : [id];
    const places: Places = {};
    for (const one of ids) {
      const box = this.boxes.get(one);
      if (box) places[one] = { x: box.x + by.x * step, y: box.y + by.y * step };
    }
    this.#carried = undefined;
    this.canvas.arrange(this.#moveEdit(places));
    this.#carried = undefined;
  }

  align(by: Alignment): Promise<void> {
    return this.#place(aligned(this.selectedBoxes, by), 'alignCanvas');
  }

  distribute(axis: Axis): Promise<void> {
    return this.#place(distributed(this.selectedBoxes, axis), 'distributeCanvas');
  }

  /** Lays out what is selected, or everything where fewer than two are. */
  async layout(direction: Direction): Promise<void> {
    const { autoLayout } = await import('./auto-layout.ts');
    const boxes = this.selectedBoxes.size > 1 ? this.selectedBoxes : this.boxes;
    const isFrame = (id: string) => this.canvas.items[id]?.kind === 'frame';
    const links = this.edges.map(({ source, target }) => [source, target] as const);
    const places: Places = {};
    const items: ItemEdit = {};
    for (const [id, box] of autoLayout(boxes, isFrame, links, direction)) {
      if (this.canvas.laid.has(id)) places[id] = box;
      else items[id] = boxAsStored(box);
    }
    await this.canvas.edit({ places, items }, 'layoutCanvas');
  }

  // ------------------------------------------------ what is made and taken away

  /** Puts a new item around `middle`, selected, and opened to be written in where it has words. */
  async add(item: CanvasItem, middle: Point): Promise<void> {
    if (this.full) return;
    const { width, height } = item;
    const corner = { x: middle.x - width / 2, y: middle.y - height / 2 };
    const id = newItemName();
    const made = {
      ...item,
      ...freeBox(boxAsStored({ width, height, ...corner }), this.boxes, 2 * GRID),
    };
    const written = this.canvas.edit({ items: { [id]: made } }, 'addCanvasItem');
    this.selectOnly([id]);
    this.editing = item.kind === 'reference' ? undefined : id;
    await written;
  }

  addSticky(at: Point): Promise<void> {
    return this.add({ kind: 'sticky', x: 0, y: 0, ...SIZES.sticky, text: '', color: 'amber' }, at);
  }

  addFrame(at: Point): Promise<void> {
    const order = nextOrder(this.canvas.items);
    return this.add({ kind: 'frame', x: 0, y: 0, ...SIZES.frame, title: '', order }, at);
  }

  addShape(shape: ShapeKind, at: Point): Promise<void> {
    return this.add({ kind: 'shape', shape, x: 0, y: 0, ...SIZES.shape, label: '' }, at);
  }

  addReference(targetKind: ReferenceTarget, targetId: string, at: Point): Promise<void> {
    const size = SIZES.reference;
    return this.add({ kind: 'reference', targetKind, targetId, x: 0, y: 0, ...size }, at);
  }

  /** Draws an arrow from one element to another, once: a pair joined already is left as it is. */
  async connect(from: string, to: string): Promise<void> {
    const joined = this.canvas.edges.some(([, edge]) => edge.from === from && edge.to === to);
    if (from === to || joined || this.canvas.edges.length >= CANVAS_EDGES_MAX) return;
    const id = newEdgeName();
    const written = this.canvas.edit(
      { edges: { [id]: { from, to, toEnd: 'arrow' } } },
      'connectCanvas',
    );
    this.selectOnly([id]);
    await written;
  }

  /** Joins the two elements selected, from the one selected first. */
  async connectSelected(): Promise<void> {
    const [from, to, ...more] = [...this.selected].filter((id) => this.boxes.has(id));
    if (from && to && more.length === 0) await this.connect(from, to);
  }

  /** Takes away the items and the arrows selected, and the arrows of those items; never a card. */
  async removeSelected(): Promise<void> {
    const { items } = this.canvas;
    const isGone = (id: string) => this.selected.has(id) && id in items;
    const edges = this.canvas.edges.filter(
      ([id, { from, to }]) => this.selected.has(id) || isGone(from) || isGone(to),
    );
    const none = (gone: readonly (readonly [string, unknown])[]) =>
      Object.fromEntries(gone.map(([id]) => [id, null]));
    const edit = { items: none(this.selectedItems), edges: none(edges) };
    this.selected.clear();
    this.editing = undefined;
    await this.canvas.edit(edit, 'removeCanvasItems');
  }

  // ------------------------------------------------ what is written of one

  /** Ends the writing in `id` without a change; words refused before are given up. */
  leave(id: string): void {
    if (this.editing === id) this.editing = undefined;
    this.drafts.delete(id);
  }

  /** Writes a text of an item, where it is another than it was, and ends the writing. */
  async write(id: string, member: 'text' | 'title' | 'label', words: string): Promise<void> {
    const item: object | undefined = this.canvas.items[id];
    this.leave(id);
    if (!item || Reflect.get(item, member) === words) return;
    const edit = { items: { [id]: { [member]: words } } };
    if (!(await this.canvas.edit(edit, 'writeCanvasItem'))) this.#keepDraft(id, words);
  }

  /** The words were refused, which was told: they stay in the field, open again. */
  #keepDraft(id: string, words: string): void {
    this.drafts.set(id, words);
    this.editing ??= id;
  }

  async changeEdges(change: (edge: DrawnEdge) => Partial<DrawnEdge>): Promise<void> {
    const edges = this.selectedEdges.map(([id, edge]) => [id, change(edge)] as const);
    await this.canvas.edit({ edges: Object.fromEntries(edges) }, 'changeCanvasEdge');
  }

  async writeEdge(id: string, label: string): Promise<void> {
    this.leave(id);
    const edit = { edges: { [id]: { label } } };
    if (!(await this.canvas.edit(edit, 'changeCanvasEdge'))) this.#keepDraft(id, label);
  }

  async recolor(color: CanvasColor): Promise<void> {
    const items = this.selectedItems.filter(([, item]) => item.kind !== 'reference');
    await this.canvas.edit(
      {
        items: Object.fromEntries(items.map(([id]) => [id, { color }])),
        edges: Object.fromEntries(this.selectedEdges.map(([id]) => [id, { color }])),
      },
      'recolorCanvas',
    );
  }

  /** Puts the frame `id` one slide earlier or later, and gives every frame its place anew. */
  async moveSlide(id: string, by: -1 | 1): Promise<void> {
    const ids = this.slides.map(([frame]) => frame);
    const at = ids.indexOf(id);
    const other = ids[at + by];
    if (at < 0 || other === undefined) return;
    [ids[at], ids[at + by]] = [other, id];
    await this.canvas.edit(
      { items: Object.fromEntries(ids.map((frame, order) => [frame, { order }])) },
      'orderCanvasFrames',
    );
  }
}
