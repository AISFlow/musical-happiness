/**
 * What lies on a canvas view beside its cards: sticky notes, frames, shapes
 * and references (`canvasItems`), and the arrows drawn from one element to
 * another (`canvasEdges`), each by a name of its own. The server holds them
 * to the same bounds (crates/model/src/view_canvas/). What is no item or no
 * edge is left out as it is read, and never written. A name tells what it is
 * of: a card's is its identifier, a drawn edge's begins with `e_`, and an
 * item's is any other.
 *
 * A change is written as what it changes of each element (`Changes`), put
 * over what the view holds at the time: a note moved by one person and
 * rewritten by another keeps both.
 */
import { CANVAS } from '$lib/api/contract-bounds.ts';
import type { Point } from '$lib/logic/viewport.ts';
import { createId } from '$lib/logic/wire.ts';

/** The most items and drawn edges a view holds. */
export const CANVAS_ITEMS_MAX = 500;
export const CANVAS_EDGES_MAX = 2000;
/** The shortest and the longest side of an item. */
export const ITEM_SIDE = { min: 40, max: 20_000 } as const;
/** The most characters of each text. */
export const STICKY_TEXT_MAX = 4000;
export const FRAME_TITLE_MAX = 160;
export const SHAPE_LABEL_MAX = 500;
export const EDGE_LABEL_MAX = 160;

export const CANVAS_COLORS = ['amber', 'blue', 'green', 'pink', 'purple', 'neutral'] as const;
export type CanvasColor = (typeof CANVAS_COLORS)[number];
export const SHAPES = ['rect', 'ellipse', 'diamond', 'callout'] as const;
export type ShapeKind = (typeof SHAPES)[number];
export type EdgeEnd = 'none' | 'arrow';
/** What a reference names: a page of a wiki, or a paper by its citation key. Never a diary. */
export type ReferenceTarget = 'wiki' | 'paper';

/** A rectangle on the plane. */
export interface Box extends Point {
  readonly width: number;
  readonly height: number;
}

export interface StickyItem extends Box {
  readonly kind: 'sticky';
  readonly text: string;
  readonly color?: CanvasColor;
}
export interface FrameItem extends Box {
  readonly kind: 'frame';
  readonly title: string;
  readonly color?: CanvasColor;
  /** Its place among the slides. */
  readonly order: number;
}
export interface ShapeItem extends Box {
  readonly kind: 'shape';
  readonly shape: ShapeKind;
  readonly label: string;
  readonly color?: CanvasColor;
}
/** What it names is called what each reader may read of it: the board keeps no title. */
export interface ReferenceItem extends Box {
  readonly kind: 'reference';
  readonly targetKind: ReferenceTarget;
  readonly targetId: string;
}
export type CanvasItem = StickyItem | FrameItem | ShapeItem | ReferenceItem;

export interface DrawnEdge {
  readonly from: string;
  readonly to: string;
  readonly label?: string;
  /** Nothing where it is left out. */
  readonly fromEnd?: EdgeEnd;
  /** An arrow where it is left out. */
  readonly toEnd?: EdgeEnd;
  readonly color?: CanvasColor;
  readonly dashed?: boolean;
}

export type Items = Readonly<Record<string, CanvasItem>>;
export type Edges = Readonly<Record<string, DrawnEdge>>;
/** Any member of any kind of item. */
export type ItemChange = Partial<
  Omit<StickyItem, 'kind'> &
    Omit<FrameItem, 'kind'> &
    Omit<ShapeItem, 'kind'> &
    Omit<ReferenceItem, 'kind'>
>;
/** What is changed of each element named: some of its members, all of a new one, or null: gone. */
export type Changes<Whole> = Readonly<Record<string, Whole | Partial<Whole> | null>>;

const within = (value: number, min: number, max: number) =>
  Math.round(Math.min(max, Math.max(min, value)));

/** A rectangle as it may be stored: whole and within bounds. */
export function boxAsStored(box: Box): Box {
  return {
    x: within(box.x, CANVAS.coordinateMin, CANVAS.coordinateMax),
    y: within(box.y, CANVAS.coordinateMin, CANVAS.coordinateMax),
    width: within(box.width, ITEM_SIDE.min, ITEM_SIDE.max),
    height: within(box.height, ITEM_SIDE.min, ITEM_SIDE.max),
  };
}

type Raw = Readonly<Record<string, unknown>>;

function isRecord(value: unknown): value is Raw {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isText(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    !value.includes('\0') &&
    // Counted by characters, as the server counts them, where the units say it may be too long.
    (value.length <= max || Array.from(value).length <= max)
  );
}

function isNumber(value: unknown, min: number, max: number): value is number {
  return typeof value === 'number' && value >= min && value <= max;
}

/** The first `max` characters of what was typed, without what the server refuses in a text. */
export function cutText(text: string, max: number): string {
  return Array.from(text.replaceAll('\0', '')).slice(0, max).join('');
}

function oneOf<const Word extends string>(words: readonly Word[], value: unknown) {
  return words.find((word) => word === value);
}

function boxOfRaw(raw: Raw): Box | undefined {
  const { x, y, width, height } = raw;
  const { min, max } = ITEM_SIDE;
  return isNumber(x, CANVAS.coordinateMin, CANVAS.coordinateMax) &&
    isNumber(y, CANVAS.coordinateMin, CANVAS.coordinateMax) &&
    isNumber(width, min, max) &&
    isNumber(height, min, max)
    ? { x, y, width, height }
    : undefined;
}

/** The color of an element, as a member to spread: none where it names none that is known. */
function colorOf(raw: Raw): { color?: CanvasColor } {
  const color = oneOf(CANVAS_COLORS, raw.color);
  return color ? { color } : {};
}

/** What an element is named by: a card's identifier, or a name made here. */
const LOCAL_ID = /^[A-Za-z0-9_-]{1,64}$/;
const EDGE_NAME = 'e_';
/** The identifier of a block, such as a card. */
const BLOCK_ID = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/;

export const newItemName = () => `i_${createId('none')}`;
export const newEdgeName = () => `${EDGE_NAME}${createId('none')}`;
const isEdgeName = (id: string) => LOCAL_ID.test(id) && id.startsWith(EDGE_NAME);
const isItemName = (id: string) =>
  LOCAL_ID.test(id) && !id.startsWith(EDGE_NAME) && !BLOCK_ID.test(id);

/** The citation key of a paper, as crates/model/src/paper/citekey.rs holds one. */
const CITEKEY = /^[A-Za-z0-9_](?:[A-Za-z0-9_:.+-]{0,98}[A-Za-z0-9_])?$/;

export function isReferenceTarget(kind: ReferenceTarget, id: unknown): id is string {
  return typeof id === 'string' && (kind === 'wiki' ? LOCAL_ID : CITEKEY).test(id);
}

/** The item `value` is, if it is one. */
export function itemOf(value: unknown): CanvasItem | undefined {
  if (!isRecord(value)) return undefined;
  const box = boxOfRaw(value);
  if (!box) return undefined;
  switch (value.kind) {
    case 'sticky':
      return isText(value.text, STICKY_TEXT_MAX)
        ? { kind: 'sticky', ...box, text: value.text, ...colorOf(value) }
        : undefined;
    case 'frame':
      return isText(value.title, FRAME_TITLE_MAX) && isNumber(value.order, 0, 65_535)
        ? { kind: 'frame', ...box, title: value.title, order: value.order, ...colorOf(value) }
        : undefined;
    case 'shape': {
      const shape = oneOf(SHAPES, value.shape);
      return shape && isText(value.label, SHAPE_LABEL_MAX)
        ? { kind: 'shape', shape, ...box, label: value.label, ...colorOf(value) }
        : undefined;
    }
    case 'reference': {
      const { targetId } = value;
      const targetKind = oneOf(['wiki', 'paper'], value.targetKind);
      if (!targetKind || !isReferenceTarget(targetKind, targetId)) return undefined;
      return { kind: 'reference', targetKind, targetId, ...box };
    }
    default:
      return undefined;
  }
}

/** The edge `value` is, if it is one. */
export function edgeOf(value: unknown): DrawnEdge | undefined {
  if (!isRecord(value)) return undefined;
  const { from, to, label, dashed } = value;
  if (typeof from !== 'string' || typeof to !== 'string' || from === to) return undefined;
  if (!LOCAL_ID.test(from) || !LOCAL_ID.test(to)) return undefined;
  const fromEnd = oneOf(['none', 'arrow'], value.fromEnd);
  const toEnd = oneOf(['none', 'arrow'], value.toEnd);
  return {
    from,
    to,
    ...(isText(label, EDGE_LABEL_MAX) && label !== '' ? { label } : {}),
    ...(fromEnd ? { fromEnd } : {}),
    ...(toEnd ? { toEnd } : {}),
    ...colorOf(value),
    ...(dashed === true ? { dashed } : {}),
  };
}

function storedSet<One>(
  stored: unknown,
  isName: (id: string) => boolean,
  read: (value: unknown) => One | undefined,
): Record<string, One> {
  if (!isRecord(stored)) return {};
  return Object.fromEntries(
    Object.entries(stored).flatMap(([id, value]) => {
      const one = isName(id) ? read(value) : undefined;
      return one ? [[id, one]] : [];
    }),
  );
}

/** The items a view keeps, of what it stored. */
export function storedItems(stored: unknown): Record<string, CanvasItem> {
  return storedSet(stored, isItemName, itemOf);
}

/** The drawn edges a view keeps, of what it stored. */
export function storedEdges(stored: unknown): Record<string, DrawnEdge> {
  return storedSet(stored, isEdgeName, edgeOf);
}

/**
 * `held` with `changes` put over it. A change of some members of what is no longer there
 * (another person took it away meanwhile) makes nothing.
 */
function changed<One extends object>(
  held: Readonly<Record<string, One>>,
  changes: Changes<One>,
  read: (value: unknown) => One | undefined,
): Record<string, One> {
  const next = new Map(Object.entries(held));
  for (const [id, change] of Object.entries(changes)) {
    const one = change && read({ ...next.get(id), ...change });
    if (one) next.set(id, one);
    else if (change === null) next.delete(id);
  }
  return Object.fromEntries(next);
}

export function changedItems(held: Items, changes: Changes<CanvasItem>): Items {
  return changed(held, changes, itemOf);
}

export function changedEdges(held: Edges, changes: Changes<DrawnEdge>): Edges {
  return changed(held, changes, edgeOf);
}

/**
 * What takes `changes` back from `after`, which they made of `held`: the members they change
 * as they were, everything of what they take away, and nothing of what they make. Of what was
 * gone already they changed nothing, and nothing is taken back.
 */
export function changesBack<One extends object>(
  held: Readonly<Record<string, One>>,
  changes: Changes<One>,
  after: Readonly<Record<string, One>>,
): Changes<One> {
  const back: Record<string, One | Partial<One> | null> = {};
  for (const [id, change] of Object.entries(changes)) {
    const was = held[id];
    if (was) {
      const members = Object.keys(change ?? was) as (keyof One)[];
      back[id] = Object.fromEntries(members.map((member) => [member, was[member]])) as Partial<One>;
    } else if (Object.hasOwn(after, id)) back[id] = null;
  }
  return back;
}

/** The edges of `edges` whose both ends are among `present`. */
export function edgesBetween(
  edges: Edges,
  present: { has(id: string): boolean },
): [string, DrawnEdge][] {
  return Object.entries(edges).filter(([, edge]) => present.has(edge.from) && present.has(edge.to));
}

export type FrameEntry = readonly [id: string, frame: FrameItem];

/** The frames in the order they are shown one after another: by place, then from the top left. */
export function slidesOf(items: Items): FrameEntry[] {
  return Object.entries(items)
    .filter((entry): entry is [string, FrameItem] => entry[1].kind === 'frame')
    .sort(([, one], [, other]) => one.order - other.order || one.y - other.y || one.x - other.x);
}

/** The next free place among the slides. */
export function nextOrder(items: Items): number {
  return Math.min(65_535, Math.max(0, ...slidesOf(items).map(([, frame]) => frame.order + 1)));
}
