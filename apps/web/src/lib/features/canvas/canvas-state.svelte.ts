/**
 * What a canvas view holds while it is shown: where it is looked at from,
 * the cards moved and not yet written, and where every card is drawn.
 *
 * A move is shown at once and written a moment after the last one
 * (`FLUSH_AFTER`), all moves together as one change of the view, which undo
 * takes back (canvas-writes.ts): over the places the view holds when it is
 * written, so that a card another person moved meanwhile keeps its place.
 * One write is under way at a time; moves made meanwhile wait for it. A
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
import { manualComparator } from '$lib/logic/sort.ts';
import { type Point, type Viewport } from '$lib/logic/viewport.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { keepLook, lookKey } from '$lib/state/view-looks.ts';

import {
  layoutCards,
  placeOf,
  relationArrows,
  storedPositions,
  storedViewport,
  viewportOf,
  type Arrow,
  type Positions,
} from './canvas.ts';
import { moveCanvasCards } from './canvas-writes.ts';

/** How long after the last move the moves are written. */
export const FLUSH_AFTER = 400;
/** Where a reader last looked at each canvas from on this device, among their ways of looking. */
export const VIEWPORT_LOOK = 'canvas-viewport';

export interface CanvasSource {
  readonly board: BoardStore;
  readonly view: BoardView;
  readonly cards: readonly Card[];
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
  #pending: Record<string, Point> = {};
  /** The write under way, if any: the next waits for it. */
  #writing: Promise<void> = Promise.resolve();
  #flushTimer: ReturnType<typeof setTimeout> | undefined;
  /** What this device keeps for the view now, as written: the same look is not written again. */
  #kept: string | undefined;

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

  /** Where each card shown is drawn. */
  readonly laid = $derived.by(() => {
    const { view, cards } = this.#source();
    const places = { ...storedPositions(view.fields.canvasPositions), ...this.moves };
    return layoutCards(
      cards.map((card) => card.id),
      places,
      this.#order,
    );
  });

  readonly arrows: Arrow[] = $derived.by(() => {
    const { board, cards } = this.#source();
    return relationArrows(cards, board.board?.cardProperties ?? [], this.laid);
  });

  get #editable(): boolean {
    return this.#board.canEdit;
  }

  /** Shows the card at `point` while it is dragged; nothing is written. */
  preview(cardId: string, point: Point): void {
    this.moves = { ...this.moves, [cardId]: placeOf(point) };
  }

  /** Puts the card at `point`, to be written with the other moves of the moment. */
  move(cardId: string, point: Point): void {
    const place = placeOf(point);
    this.moves = { ...this.moves, [cardId]: place };
    if (!this.#editable) return;
    this.#pending[cardId] = place;
    clearTimeout(this.#flushTimer);
    this.#flushTimer = setTimeout(() => void this.flush(), FLUSH_AFTER);
  }

  /** Writes the moves not written yet, as one change of the view, once the write under way ends. */
  flush(description = 'moveCanvasCards'): Promise<void> {
    clearTimeout(this.#flushTimer);
    const next = this.#writing.then(() => this.#write(description));
    // dropped: the queue goes on past a failed write; `next`, returned, carries the error to the caller
    this.#writing = next.catch(() => undefined);
    return next;
  }

  async #write(description: string): Promise<void> {
    const written = this.#pending;
    if (Object.keys(written).length === 0) return;
    this.#pending = {};
    try {
      // Refused, it is told (performBoardAction): what is shown goes back to what the view holds.
      await moveCanvasCards(this.#board, this.#viewId, written, description);
    } finally {
      // The view holds them now, or took them back: either way they are the view's to show.
      this.moves = Object.fromEntries(
        Object.entries(this.moves).filter(([cardId, place]) => written[cardId] !== place),
      );
    }
  }

  /** Puts a card just made at `point` and writes it at once. */
  async place(cardId: string, point: Point): Promise<void> {
    this.#pending[cardId] = placeOf(point);
    await this.flush('placeCanvasCard');
  }

  /** Looks at the plane from `next`, kept on this device at once unless `keep` is false. */
  look(next: Viewport, keep = true): void {
    this.viewport = next;
    if (!keep) return;
    const kept = JSON.stringify(viewportOf(next));
    if (kept === this.#kept) return;
    this.#kept = kept;
    // Storage off or full, no reader, or the session it was opened in over: nothing is kept.
    keepLook(this.#reader, VIEWPORT_LOOK, this.#viewId, kept);
  }

  /** Writes what waits, now: the view is left. */
  close(): void {
    void this.flush();
  }
}
