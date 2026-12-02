/**
 * What a canvas view holds while it is shown: where it is looked at from,
 * the cards moved and not yet written, and where every card is drawn.
 *
 * A move is shown at once and written a moment after the last one
 * (`FLUSH_AFTER`), all moves together as one change of the view, which undo
 * takes back. What is written is the view's places as they are then, with
 * the moves over them (`mergedPositions`), so that a card another person
 * moved meanwhile keeps its place. Where the plane is looked at from is
 * written as it settles, and is no change undo takes back. A reader who may
 * not change the board moves cards and the plane for themselves alone: none
 * of it is written.
 */
import { type Point, type Viewport } from '$lib/logic/viewport.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/index.ts';

import {
  layoutCards,
  mergedPositions,
  placeOf,
  relationArrows,
  storedPositions,
  storedViewport,
  viewportOf,
  type Arrow,
  type Positions,
} from './canvas.ts';

/** How long after the last move the moves are written. */
export const FLUSH_AFTER = 400;
/** How long after the plane last moved where it is looked at from is written. */
const VIEWPORT_AFTER = 1000;

export interface CanvasSource {
  readonly board: BoardStore;
  readonly view: BoardView;
  readonly cards: readonly Card[];
}

export class CanvasState {
  readonly #source: () => CanvasSource;
  /** Where the plane is looked at from; none until the view says, or the screen is measured. */
  viewport = $state<Viewport | undefined>();
  /** Places shown over the view's own: moves not written yet, and a card being dragged. */
  moves = $state.raw<Positions>({});
  #pending: Record<string, Point> = {};
  #flushTimer: ReturnType<typeof setTimeout> | undefined;
  #viewportTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(source: () => CanvasSource) {
    this.#source = source;
    const stored = source().view.fields.canvasViewport;
    if (stored !== undefined) this.viewport = storedViewport(stored);
  }

  /** Where each card shown is drawn. */
  readonly laid = $derived.by(() => {
    const { view, cards } = this.#source();
    const places = { ...storedPositions(view.fields.canvasPositions), ...this.moves };
    return layoutCards(
      cards.map((card) => card.id),
      places,
    );
  });

  readonly arrows: Arrow[] = $derived.by(() => {
    const { board, cards } = this.#source();
    return relationArrows(cards, board.board?.cardProperties ?? [], this.laid);
  });

  get #editable(): boolean {
    return this.#source().board.canEdit;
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

  /** Writes the moves not written yet, as one change of the view. */
  async flush(description = 'moveCanvasCards'): Promise<void> {
    clearTimeout(this.#flushTimer);
    const written = this.#pending;
    if (Object.keys(written).length === 0) return;
    this.#pending = {};
    const { board, view } = this.#source();
    const onBoard = board.cards.map((card) => card.id);
    const current = board.view(view.id)?.fields.canvasPositions;
    try {
      await board.setViewFields(
        view.id,
        { canvasPositions: mergedPositions(current, written, onBoard) },
        description,
      );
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

  /** Looks at the plane from `next`; written once it settles, for a reader who may change the view. */
  look(next: Viewport, write = true): void {
    this.viewport = next;
    if (!write || !this.#editable) return;
    clearTimeout(this.#viewportTimer);
    this.#viewportTimer = setTimeout(() => {
      this.#writeViewport();
    }, VIEWPORT_AFTER);
  }

  #writeViewport(): void {
    clearTimeout(this.#viewportTimer);
    this.#viewportTimer = undefined;
    const { board, view } = this.#source();
    const shown = this.viewport;
    if (!shown || !this.#editable) return;
    const stored = board.view(view.id)?.fields.canvasViewport;
    const next = viewportOf(shown);
    if (stored?.x === next.x && stored.y === next.y && stored.zoom === next.zoom) return;
    void board.writeView(
      view.id,
      { updatedFields: { canvasViewport: next } },
      stored
        ? { updatedFields: { canvasViewport: stored } }
        : { deletedFields: ['canvasViewport'] },
    );
  }

  /** Writes what waits, now: the view is left. */
  close(): void {
    if (this.#viewportTimer !== undefined) this.#writeViewport();
    void this.flush();
  }
}
