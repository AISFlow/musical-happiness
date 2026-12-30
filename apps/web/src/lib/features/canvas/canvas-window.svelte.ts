/**
 * Which elements of a canvas are made, of however many lie on it: those near sight, a few in
 * each frame, and those that something holds on to. What is in sight and not made is painted
 * instead (CanvasPicture.svelte), so nothing is missing while the plane moves, and a plane
 * looked at from so far that there would be too many of them is painted whole.
 *
 * Held are the elements the Tab key goes to next, the one under the pointer, which is made
 * before it is pressed, and the one being written in. A line is made where both its ends are.
 * What is selected and not made is given to Svelte Flow as `hidden`: it moves with the others
 * and is let go of with them.
 */
import { keptList } from '$lib/logic/kept-list.ts';
import type { Box as Sight, Point, Viewport } from '$lib/logic/viewport.ts';

import { CARD_HEIGHT, CARD_WIDTH } from './canvas.ts';
import { foundAt, heldOn, madeNext, nearIn, reaches, sightOf } from './canvas-window.ts';
import type { CanvasFlowEdge, CanvasFlowNode } from './flow-nodes.ts';
import type { Whiteboard } from './whiteboard.svelte.ts';

/** A canvas of fewer elements is made whole. */
export const WINDOW_FROM = 100;
/** The most elements made near sight, on a screen of ordinary size. */
const MOST = 130;
/** How much of the screen's size what is made reaches past it. */
const ROOM = 0.0625;

/** What a plane is looked at on. */
export interface Screen {
  readonly whiteboard: Whiteboard;
  readonly viewport: () => Viewport;
  readonly width: () => number;
  readonly height: () => number;
}

export interface CanvasWindowSource extends Screen {
  /** The element or the drawn arrow that had the focus last. */
  readonly focused: () => string | undefined;
}

export class CanvasWindow {
  readonly #source: CanvasWindowSource;
  /** Those near sight made so far. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- made anew, never mutated later
  #made = $state.raw<ReadonlySet<string>>(new Set());
  #under = $state.raw<readonly string[]>([]);
  #pressed = false;
  #band: Sight | undefined;
  /** Whether there was too much near sight to make it. */
  #isTooMuch = false;
  /** The hidden stand-in of each node, the same one while the node is. */
  readonly #hidden = new WeakMap<CanvasFlowNode, CanvasFlowNode>();

  constructor(source: CanvasWindowSource) {
    this.#source = source;
  }

  readonly windowed = $derived.by(() => this.#source.whiteboard.boxes.size >= WINDOW_FROM);

  /** What is near sight: the same until the plane has moved by that room. */
  readonly #near = $derived.by(() => {
    const { viewport, width, height } = this.#source;
    const sight = sightOf(viewport(), width(), height());
    if (this.#band && reaches(this.#band, sight)) return this.#band;
    this.#band = sightOf(viewport(), width(), height(), ROOM);
    return this.#band;
  });

  readonly #most = $derived.by(() => {
    // A large screen makes as many as it shows at their full size, where they are read.
    const cards = (this.#source.width() * this.#source.height()) / (CARD_WIDTH * CARD_HEIGHT);
    return Math.max(MOST, 1.2 * cards);
  });

  /** What is to be made near sight; nothing where that is too much. */
  readonly #wanted = $derived.by(
    keptList(() => {
      if (!this.windowed || this.#source.width() === 0) return [];
      const near = nearIn(this.#near, this.#source.whiteboard.boxes);
      // Made again only once it is well fewer, so that a move at that very number does not make
      // and take away all of them again and again.
      this.#isTooMuch = near.length > this.#most * (this.#isTooMuch ? 0.8 : 1);
      return this.#isTooMuch ? [] : near;
    }),
  );

  readonly #held = $derived.by(() => {
    const { nodes, canvas, editing } = this.#source.whiteboard;
    const ids = nodes.map(({ id }) => id);
    return heldOn(ids, canvas.edges, this.#source.focused(), [...this.#under, editing]);
  });

  /** Whether the element of a name is made; every other one is painted, where it is in sight. */
  readonly isMade = $derived.by(() => {
    if (!this.windowed) return () => true;
    const [made, held] = [this.#made, this.#held];
    return (id: string) => made.has(id) || held.has(id);
  });

  /** What Svelte Flow is given: in the order of all of them, which is the order of Tab. */
  readonly nodes: CanvasFlowNode[] = $derived.by(() => {
    const { nodes } = this.#source.whiteboard;
    if (!this.windowed) return nodes;
    return nodes.flatMap((node) => {
      if (this.isMade(node.id)) return [node];
      return node.selected ? [this.#hiddenOf(node)] : [];
    });
  });
  readonly edges: CanvasFlowEdge[] = $derived.by(() => {
    const { edges } = this.#source.whiteboard;
    if (!this.windowed) return edges;
    const { isMade } = this;
    return edges.filter(
      ({ source, target, selected }) => (isMade(source) && isMade(target)) || selected,
    );
  });

  #hiddenOf(node: CanvasFlowNode): CanvasFlowNode {
    let hidden = this.#hidden.get(node);
    if (!hidden) {
      hidden = { ...node, hidden: true };
      this.#hidden.set(node, hidden);
    }
    return hidden;
  }

  /** An effect of the canvas: in the next frame a few more are made, or a few taken away. */
  readonly follow = (): (() => void) | undefined => {
    const next = madeNext(this.#made, this.#wanted, this.#most);
    if (next === this.#made) return undefined;
    const frame = requestAnimationFrame(() => {
      this.#made = next;
    });
    return () => {
      cancelAnimationFrame(frame);
    };
  };

  /** What a press at `point` of the plane would find, made or painted. */
  at(point: Point): string[] {
    const { nodes, edges } = this.#source.whiteboard;
    return foundAt(point, nodes, edges, this.#source.viewport().zoom);
  }

  /** The pointer is over `point`, on the element `id` where one is made there. */
  hover(point: Point, id?: string): void {
    if (!this.windowed || this.#pressed) return;
    const under = id === undefined ? this.at(point) : [id];
    if (under.join() !== this.#under.join()) this.#under = under;
  }

  /** The pointer is pressed: what was under it is held on to until it is let go, wherever it goes. */
  press(point: Point, id?: string): void {
    this.hover(point, id);
    this.#pressed = true;
  }

  readonly release = (): void => {
    this.#pressed = false;
  };
}
