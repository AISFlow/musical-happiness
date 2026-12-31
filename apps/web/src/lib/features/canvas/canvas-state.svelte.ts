/**
 * What a canvas view holds while it is shown: where it is looked at from,
 * what was changed and is not yet written, and where every card, note,
 * frame, shape, reference and arrow is drawn.
 *
 * A change is shown at once. Moves are written a moment after the last one
 * (`FLUSH_AFTER`), all together as one change of the view, which undo takes
 * back (canvas-writes.ts): over what the view holds when it is written, so
 * that a card another person moved meanwhile keeps its place. The change has
 * its place among the steps of undo from the first move on, so that an undo
 * asked before it is written takes back that and nothing older. What is made,
 * written or taken away is a change of its own, written at once (`edit`).
 * One write is under way at a time; changes made meanwhile wait for it. A
 * reader who may not change the board moves cards for themselves alone:
 * none of it is written.
 *
 * Where the plane is looked at from is the reader's own way of looking, not
 * the view's: this device keeps it for the reader and the view as it moves
 * (lib/state/view-looks.ts), and the view opens there again, a reload too. Kept as
 * it is made, never later, and only while this device is signed in as the
 * reader the canvas was opened for, it is not written back after signing out
 * forgets it, in this tab or another, and nobody else signed in here reads
 * it. Nothing of it is written to the board, so nobody else's plane moves
 * with it, and every reader keeps theirs, one who may only read the board
 * too; one without an account keeps it for the visit.
 *
 * The board and the view are those the canvas was made for, kept: a write
 * that ends after the canvas is gone still goes to its own view.
 */
import { readStoredJson } from '$lib/device-storage.ts';
import {
  changedEdges,
  changedItems,
  edgesBetween,
  storedEdges,
  storedItems,
  type CanvasItem,
  type Changes,
  type DrawnEdge,
  type Items,
} from '$lib/logic/canvas-items.ts';
import { propertiesThatMeetFilterGroup } from '$lib/logic/filter.ts';
import { manualComparator } from '$lib/logic/sort.ts';
import { type Point, type Viewport } from '$lib/logic/viewport.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { newCardDraft } from '$lib/state/card-drafts.ts';
import { whileHere } from '$lib/state/here.ts';
import { keepLook, lookKey } from '$lib/state/view-looks.ts';

import {
  CARD_HEIGHT,
  CARD_WIDTH,
  layoutCards,
  placeOf,
  relationArrows,
  storedPositions,
  storedViewport,
  viewportOf,
  type Arrow,
  type Positions,
} from './canvas.ts';
import { isEmptyEdit, writeCanvas, type CanvasEdit } from './canvas-writes.ts';

/** How long after the last move the moves are written. */
export const FLUSH_AFTER = 400;
/** Where a reader last looked at each canvas from on this device, among their ways of looking. */
export const VIEWPORT_LOOK = 'canvas-viewport';

export interface CanvasSource {
  readonly board: BoardStore;
  readonly view: BoardView;
  readonly cards: readonly Card[];
}

/** `later` put over `earlier`, change by change; what was taken away or made whole is told whole. */
function merged<One extends object>(earlier: Changes<One>, later: Changes<One>): Changes<One> {
  const next = { ...earlier } as Record<string, One | Partial<One> | null>;
  for (const [id, change] of Object.entries(later)) {
    next[id] = change && { ...next[id], ...change };
  }
  return next;
}

/** Each place as it is stored: what is shown and what is written are told apart by it. */
function asStored(places: CanvasEdit['places'] = {}): Record<string, Point> {
  return Object.fromEntries(
    Object.entries(places).flatMap(([id, point]) => (point ? [[id, placeOf(point)]] : [])),
  );
}

/** `shown` without the places that are the ones `written`: the others were moved again since. */
function placesLeft(shown: Positions, written: NonNullable<CanvasEdit['places']>): Positions {
  return Object.fromEntries(
    Object.entries(shown).filter(([id, { x, y }]) => {
      const place = written[id];
      return place?.x !== x || place.y !== y;
    }),
  );
}

/** `shown` without the members that are as they were `written`: the others changed since. */
function changesLeft<One extends object>(shown: Changes<One>, written: Changes<One>): Changes<One> {
  const left: Record<string, One | Partial<One> | null> = {};
  for (const [id, change] of Object.entries(shown)) {
    const was = written[id];
    if (was === undefined || (was !== null && change === null)) left[id] = change;
    if (!was || !change) continue;
    const members = (Object.keys(change) as (keyof One)[]).filter(
      (member) => change[member] !== was[member],
    );
    if (members.length > 0) {
      left[id] = Object.fromEntries(
        members.map((member) => [member, change[member]]),
      ) as Partial<One>;
    }
  }
  return left;
}

/** A change on its way: its place in the history (`BoardStore.inOneStep`), until it is over. */
interface Step {
  readonly groupId: string;
  readonly end: () => void;
}

export class CanvasState {
  readonly #source: () => CanvasSource;
  readonly #board: BoardStore;
  readonly #viewId: string;
  /** Who the canvas was opened for: none on a public link. */
  readonly #reader: string | undefined;
  /** Where the plane is looked at from; none until this device says, or the screen is measured. */
  viewport = $state<Viewport | undefined>();
  /** Places shown over the view's own: moves not written yet, and a card being dragged. */
  moves = $state.raw<Positions>({});
  /** The same of the items and the drawn edges, by the member. */
  itemChanges = $state.raw<Changes<CanvasItem>>({});
  edgeChanges = $state.raw<Changes<DrawnEdge>>({});
  #pending: CanvasEdit = {};
  /** The step of what is pending. */
  #step: Step | undefined;
  /** The write under way, if any: the next waits for it. */
  #writing: Promise<unknown> = Promise.resolve();
  #flushTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(source: () => CanvasSource) {
    this.#source = source;
    const { board, view } = source();
    this.#board = board;
    this.#viewId = view.id;
    this.#reader = board.workspace.me?.id;
    // A reader without an account kept none: the canvas opens as one seen first.
    const kept = this.#reader && readStoredJson(lookKey(this.#reader, VIEWPORT_LOOK, view.id));
    this.viewport = storedViewport(kept);
  }

  /** The board's cards in its own order: a card without a place has the slot of its place in it. */
  readonly #order = $derived.by(() =>
    [...this.#source().board.realCards].sort(manualComparator).map((card) => card.id),
  );

  /**
   * Where each card shown lies but for the moves not written yet. Those change with every step
   * of a drag: what only asks which cards are shown is worked out from this.
   */
  readonly #settled = $derived.by(() => {
    const { view, cards } = this.#source();
    return layoutCards(
      cards.map((card) => card.id),
      storedPositions(view.fields.canvasPositions),
      this.#order,
    );
  });

  /** Where each card shown is drawn: the same point for one that did not move. */
  readonly laid: ReadonlyMap<string, Point> = $derived.by(() => {
    const moves = Object.entries(this.moves);
    if (moves.length === 0) return this.#settled;
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- made anew, never mutated later
    const laid = new Map(this.#settled);
    for (const [id, point] of moves) if (laid.has(id)) laid.set(id, point);
    return laid;
  });

  readonly arrows: Arrow[] = $derived.by(() => {
    const { board, cards } = this.#source();
    return relationArrows(cards, board.board?.cardProperties ?? [], this.#settled);
  });

  /** The notes, frames, shapes and references as they are drawn. */
  readonly #stored = $derived.by(() => storedItems(this.#source().view.fields.canvasItems));
  readonly items: Items = $derived(changedItems(this.#stored, this.itemChanges));
  /** Read once for the view, so that an edge nobody changed stays the same object in a drag. */
  readonly #storedEdges = $derived.by(() => storedEdges(this.#source().view.fields.canvasEdges));

  /** The drawn edges between what is drawn: one to a card the view hides is not. */
  readonly edges: [string, DrawnEdge][] = $derived.by(() => {
    const { items } = this;
    const settled = this.#settled;
    return edgesBetween(changedEdges(this.#storedEdges, this.edgeChanges), {
      has: (id) => settled.has(id) || id in items,
    });
  });

  get #editable(): boolean {
    return this.#board.canEdit;
  }

  /** Shows the card at `point` while it is dragged; nothing is written. */
  preview(cardId: string, point: Point): void {
    this.show({ places: { [cardId]: point } });
  }

  /** Shows `edit` over what the view holds; nothing is written. */
  show({ places, items = {}, edges = {} }: CanvasEdit): void {
    if (places) this.moves = { ...this.moves, ...asStored(places) };
    this.itemChanges = merged(this.itemChanges, items);
    this.edgeChanges = merged(this.edgeChanges, edges);
  }

  /** Puts the card at `point`, to be written with the other moves of the moment. */
  move(cardId: string, point: Point): void {
    this.arrange({ places: { [cardId]: point } });
  }

  /** Makes `edit`, moves and sizes, to be written with the others of the moment. */
  arrange(edit: CanvasEdit): void {
    this.show(edit);
    if (!this.#editable || isEmptyEdit(edit)) return;
    if (!this.#step) this.#begin();
    this.#pending = {
      places: { ...this.#pending.places, ...asStored(edit.places) },
      items: merged(this.#pending.items ?? {}, edit.items ?? {}),
      edges: merged(this.#pending.edges ?? {}, edit.edges ?? {}),
    };
    clearTimeout(this.#flushTimer);
    this.#flushTimer = setTimeout(() => void this.flush(), FLUSH_AFTER);
  }

  /** Takes the place of a change in the history: an undo asked from now on waits for its end. */
  #begin(): void {
    void this.#board.inOneStep(
      (groupId) =>
        new Promise<void>((end) => {
          this.#step = { groupId, end };
        }),
      true,
    );
  }

  /**
   * Makes `edit` as a change of its own, once the moves before it are written. Answers whether
   * the view took it.
   */
  async edit(edit: CanvasEdit, description: string): Promise<boolean> {
    if (!this.#editable) return false;
    if (isEmptyEdit(edit)) return true;
    void this.flush();
    this.arrange(edit);
    return this.#send(description);
  }

  /** Writes what is not written yet, now. */
  async flush(): Promise<void> {
    await this.#send('moveCanvasCards');
  }

  /**
   * Writes what is not written yet, as one change of the view, once the write under way ends.
   * Answers whether the view took it.
   */
  #send(description: string): Promise<boolean> {
    clearTimeout(this.#flushTimer);
    const [written, step] = [this.#pending, this.#step];
    this.#pending = {};
    this.#step = undefined;
    const next = this.#writing
      .then(() => this.#write(written, description, step?.groupId))
      .finally(() => step?.end());
    // dropped: the queue goes on past a failed write; `next`, returned, carries the error to the caller
    this.#writing = next.catch(() => undefined);
    return next;
  }

  async #write(written: CanvasEdit, description: string, groupId?: string): Promise<boolean> {
    if (isEmptyEdit(written)) return true;
    const { places = {}, items = {}, edges = {} } = written;
    try {
      // Refused, it is told (performBoardAction): what is shown goes back to what the view holds.
      return await writeCanvas(
        this.#board,
        this.#viewId,
        {
          ...(Object.keys(places).length > 0 && { places }),
          ...(Object.keys(items).length > 0 && { items }),
          ...(Object.keys(edges).length > 0 && { edges }),
        },
        description,
        groupId,
      );
    } finally {
      // The view holds them now, or took them back: either way they are the view's to show.
      this.moves = placesLeft(this.moves, places);
      this.itemChanges = changesLeft(this.itemChanges, items);
      this.edgeChanges = changesLeft(this.edgeChanges, edges);
    }
  }

  /** Puts a card just made at `point` and writes it at once. */
  async #place(cardId: string, point: Point): Promise<void> {
    this.#pending = {
      ...this.#pending,
      places: { ...this.#pending.places, [cardId]: placeOf(point) },
    };
    await this.#send('placeCanvasCard');
  }

  /**
   * A card made around `point` of the plane: it gets what the view's filter asks for and is
   * put there. Its name is answered to a reader still on this board once both are answered:
   * one who left meanwhile finds it placed all the same, and stays where they went.
   */
  async addCard(point: Point): Promise<string | undefined> {
    const [on, into] = [this.#board, this.#source().view];
    if (!on.board || !on.canEdit) return undefined;
    const properties = propertiesThatMeetFilterGroup(
      into.fields.filter,
      on.board.cardProperties,
      on.workspace.me?.id,
    );
    return whileHere(on, async () => {
      const made = await on.createCard(await newCardDraft(on, into, properties));
      const corner = { x: point.x - CARD_WIDTH / 2, y: point.y - CARD_HEIGHT / 2 };
      if (made) await this.#place(made.id, corner);
      return made?.id;
    });
  }

  /** Looks at the plane from `next`, kept on this device at once unless `keep` is false. */
  look(next: Viewport, keep = true): void {
    this.viewport = next;
    if (!keep) return;
    // Storage off or full, no reader, or the session it was opened in over: nothing is kept,
    // and the same look asked for again is tried again.
    keepLook(this.#reader, VIEWPORT_LOOK, this.#viewId, JSON.stringify(viewportOf(next)));
  }

  /** Writes what waits, now: the view is left. */
  close(): void {
    void this.flush();
  }
}
