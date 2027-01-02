/**
 * The writes of a board, its cards and its views. A refused write restores
 * only its own optimistic values: what was changed over it stays. What is
 * sent is a copy (inverses are corrected while requests wait).
 *
 * A write whose answer was lost (no answer came: status 0) may have been
 * stored all the same. Before it is taken for refused (its step leaves the
 * history, the screen takes it back), the thing is read again: when what is
 * stored already says everything the write said, the write was stored, and
 * that reading is its answer. A refusal the server answered is a refusal.
 * What is stored may say the same because somebody else wrote the same
 * meanwhile, and a value a later change replaced cannot be told apart: the
 * write is then taken for stored, and its undo writes back a value the
 * reader did make. A completion of a card that advances its own due date is
 * stored as the card's next occurrence, not done again: a newer version of
 * the card, due on the date its rule gives next and on the chain the
 * completion hands on, holds it (`storedAsAdvance`).
 */
import type { BlockPatch, Container, ContainerPatch, BoardView } from '../logic/wire.ts';

import {
  containerOnly,
  isBackendError,
  type CardPatch,
  type CardSummary,
  type CardTelling,
} from './backend.ts';
import { keepsWhatWasWritten } from './problems.ts';
import type { BoardStore } from './board.svelte.ts';
import { reckoningOf, storedAsAdvance } from './card-advances.ts';
import { InverseValues, sameValue } from './inverse-values.ts';
import { KeptFields, type KeptValue } from './kept-fields.ts';
import type { KeptSaves } from './kept-saves.svelte.ts';
import { Inverses } from './inverses.ts';
import { applyContainerPatch, applyCardPatch, applyViewPatch } from './patches.ts';
import { PendingWrites, put, take } from './write.ts';

/** The values of a board's or a card's patch: properties by key, definitions by identifier. */
const propertyValues = new InverseValues('updatedProperties', 'deletedProperties');
const viewValues = new InverseValues('updatedFields', 'deletedFields');

export class BoardWrites {
  readonly #host: BoardStore;
  readonly #pending = new PendingWrites<Container>();
  readonly #inverses = new Inverses<ContainerPatch>('updatedProperties', 'deletedProperties');

  constructor(host: BoardStore) {
    this.#host = host;
  }

  receive(board: Container): boolean {
    return this.#pending.receive(board);
  }

  /** Keeps the inverse of a change; returns what its undo is to wait for (`Inverses.ready`). */
  keep(reverse: ContainerPatch): () => Promise<void> | undefined {
    this.#inverses.keep(this.#host.boardId, reverse);
    return () => this.#inverses.ready(reverse);
  }

  async write(patch: ContainerPatch, reverse: ContainerPatch): Promise<void> {
    const host = this.#host;
    if (!host.board) return;
    // Inverses can be corrected while requests wait. A request already sent has fixed values.
    const written = structuredClone(patch);
    host.board = applyContainerPatch(host.board, written);
    this.#pending.begin(host.boardId);
    let answer: Container | undefined;
    let restore: ContainerPatch = {};
    try {
      answer = await this.#inverses.write(
        host.boardId,
        written,
        reverse,
        (own) => patchBoardOrStored(host, written, own),
        (refused) => {
          restore = refused;
        },
      );
    } finally {
      const latest = this.#pending.end(host.boardId, answer);
      // Read anew: it may be another one, or gone, by now.
      const shown = this.#host.board;
      if (shown) {
        // Restore even if a held server version is older than a board put on screen directly.
        const current = answer
          ? shown
          : takenBack(propertyValues, applyContainerPatch, shown, written, restore);
        host.board = latest && latest.updatedAt >= current.updatedAt ? latest : current;
      }
    }
  }
}

/**
 * `shown` without what a refused write (`written`) still shows of its own: that is as `restore`
 * has it. Changes outside its writer may have replaced a value too: that one stays.
 */
function takenBack<T, P>(
  values: InverseValues,
  apply: (to: T, patch: P) => T,
  shown: T,
  written: P,
  restore: P,
): T {
  const failed = values.read(written as Record<string, unknown>);
  const own: Record<string, unknown> = {};
  for (const [field, value] of values.read(restore as Record<string, unknown>)) {
    const again: Record<string, unknown> = {};
    values.put(again, field, failed.get(field));
    if (sameValue(apply(shown, again as P), shown)) values.put(own, field, value);
  }
  return apply(shown, own as P);
}

/** How the store shows and sends the writes of its cards, or of its views. */
interface BlockWays<T, P> {
  /** The block as shown, if it is. */
  shown: (id: string) => T | undefined;
  apply: (block: T, patch: P) => T;
  /** Shows a block as it is to be, at once. */
  show: (block: T) => void;
  /** Shows what the backend says of a block (unless what is shown is newer). */
  answered: (block: T) => void;
  /**
   * Sends a write: a `quiet` one was said before (undo, redo), and tells nobody of it.
   * One sent again by its writer names the `account` it was written under.
   */
  send: (
    id: string,
    patch: P,
    own: (key: string) => boolean,
    quiet: boolean,
    account?: string,
  ) => Promise<T>;
  /**
   * Where a write the server did not read is kept until it is saved (`KeptSaves`);
   * without it, such a write is taken back as any refused one.
   */
  kept?: Pick<KeptSaves, 'keep' | 'saved'>;
}

/**
 * The writes of a board's cards, or of its views: by identifier, as `BoardWrites` for the
 * board. A write the server did not read for room or pace (`keepsWhatWasWritten`) is not
 * taken back: its values stay shown, kept field by field with the place of the write
 * among the block's writes (`KeptFields`), and are sent again, one field a request, by
 * themselves (`KeptSaves`): never folded into a later write, never sent over a value a
 * write begun later stored.
 */
export class BlockWrites<T extends { id: string; updatedAt: number }, P extends object> {
  readonly #pending = new PendingWrites<T>();
  readonly #inverses: Inverses<P>;
  readonly #values: InverseValues;
  readonly #ways: BlockWays<T, P>;
  readonly #fields = new KeptFields();

  /** `updated` and `deleted` name the map of values a patch sets and the list it clears. */
  constructor(updated: string, deleted: string, ways: BlockWays<T, P>) {
    this.#inverses = new Inverses(updated, deleted);
    this.#values = new InverseValues(updated, deleted);
    this.#ways = ways;
  }

  /** A version from the backend: true to show it now (`over`), false while writes of it are under way. */
  receive(block: T): boolean {
    return this.#pending.receive(block);
  }

  /** `block` as it is shown: with the values kept unsaved over it that no later write is writing. */
  over(block: T): T {
    const ready = this.#fields.ready(block.id);
    if (ready.size === 0) return block;
    const patch: Record<string, unknown> = {};
    for (const [field, kept] of ready) this.#values.put(patch, field, kept.value);
    return this.#ways.apply(block, patch as P);
  }

  /** A write of `patch` on `id` begins without `write` (one of several cards, an undo): its place. */
  begin(id: string, patch: P): number {
    return this.#fields.begin(id, this.#names(patch));
  }

  /** The write begun at `order` stored `patch`: what it names is no longer kept from before it. */
  stored(id: string, patch: P, order: number): void {
    this.#fields.stored(id, this.#names(patch), order);
    this.#settled(id);
  }

  /**
   * The write begun at `order` was refused with `error`: true if it is kept, the
   * server having not read it (`keepsWhatWasWritten`), each value unless a write
   * begun later stored or kept its field; it is then sent again by itself. A patch written
   * over a version of the block (`readAt`) is not kept.
   */
  refused(id: string, patch: P, order: number, error: unknown, quiet = false): boolean {
    const keeps =
      keepsWhatWasWritten(error) &&
      this.#ways.kept !== undefined &&
      (patch as { readAt?: unknown }).readAt === undefined;
    const values = keeps ? this.#values.read(patch as Record<string, unknown>) : undefined;
    this.#fields.ended(id, this.#names(patch), order, values, quiet);
    this.#settled(id, keeps ? error : undefined);
    return keeps;
  }

  /** Tells `KeptSaves` what is kept of `id` now, and of a refusal that kept more. */
  #settled(id: string, error?: unknown): void {
    const kept = this.#ways.kept;
    if (!kept) return;
    if (!this.#fields.has(id)) kept.saved(id);
    else if (error !== undefined) {
      kept.keep(
        id,
        {
          again: (account) => this.#again(id, account),
          there: () => this.#fields.has(id) && this.#ways.shown(id) !== undefined,
        },
        error,
      );
    }
  }

  #names(patch: P): string[] {
    return [...this.#values.read(patch as Record<string, unknown>).keys()];
  }

  /**
   * Sends what is kept of `id` once more, a field at a time, each once no write of it
   * begun later is under way (that write's answer says whether it is still to be sent).
   */
  async #again(id: string, account: string | undefined): Promise<void> {
    for (;;) {
      if (!this.#ways.shown(id)) {
        this.#fields.forget(id);
        this.#settled(id);
        return;
      }
      const [next] = this.#fields.ready(id);
      if (!next || !(await this.#resend(id, next[0], next[1], account))) return;
    }
  }

  /**
   * Sends a kept value alone, at its write's place and as quiet as it was. Nothing kept
   * is taken back by a refusal: one the server did not read is kept again, and any other
   * (too large alone, say) is thrown, to be told.
   */
  async #resend(
    id: string,
    field: string,
    { value, order, quiet }: KeptValue,
    account: string | undefined,
  ): Promise<boolean> {
    const patch: Record<string, unknown> = {};
    this.#values.put(patch, field, value);
    this.#fields.under(id, [field], order);
    this.#pending.begin(id);
    try {
      const answer = await this.#ways.send(id, patch as P, () => true, quiet, account);
      this.#fields.stored(id, [field], order);
      const latest = this.#pending.end(id, answer);
      if (latest) this.#ways.answered(this.over(latest));
      this.#settled(id);
      return true;
    } catch (error) {
      const latest = this.#pending.end(id);
      this.#fields.ended(id, [field], order, new Map([[field, value]]), quiet);
      this.#showHeld(latest);
      if (!keepsWhatWasWritten(error)) throw error;
      this.#settled(id, error);
      return false;
    }
  }

  /** Resolves once no write of `id` is under way. */
  settled(id: string): Promise<void> {
    return this.#pending.settled(id);
  }

  /** Keeps the inverse of a change; returns what its undo is to wait for (`Inverses.ready`). */
  keep(id: string, reverse: P): () => Promise<void> | undefined {
    this.#inverses.keep(id, reverse);
    return () => this.#inverses.ready(reverse);
  }

  /**
   * Shows `patch` on the block and sends it; on refusal takes back what is still its
   * own, but for a large body the server did not read for room or pace
   * (`keepsWhatWasWritten`): nothing was done, and what was written stays shown, kept
   * to be sent again by itself (`refused`); the write then ends as made. A `quiet`
   * write was said before (undo, redo): it tells nobody whom it names. What is kept
   * of the block stays shown whatever another write's refusal takes back.
   */
  async write(id: string, given: P, reverse: P, quiet = false): Promise<void> {
    const ways = this.#ways;
    const current = ways.shown(id);
    if (!current) return;
    const written = structuredClone(given);
    const order = this.begin(id, written);
    ways.show(ways.apply(current, written));
    this.#pending.begin(id);
    let restore = reverse;
    try {
      const answer = await this.#inverses.write(
        id,
        written,
        reverse,
        (own) => ways.send(id, written, own, quiet),
        (refused) => {
          restore = refused;
        },
      );
      this.#fields.stored(id, this.#names(written), order);
      const latest = this.#pending.end(id, answer);
      if (latest) ways.answered(this.over(latest));
      this.#settled(id);
    } catch (error) {
      const latest = this.#pending.end(id);
      const isKept = this.refused(id, written, order, error, quiet);
      const shown = this.#showHeld(latest) ? undefined : ways.shown(id);
      if (isKept) return;
      // Another version may have come on screen past `receive`, with values of its own.
      if (shown?.updatedAt === current.updatedAt) ways.show(this.over(ways.apply(shown, restore)));
      else if (shown)
        ways.show(this.over(takenBack(this.#values, ways.apply, shown, written, restore)));
      throw error;
    }
  }

  /**
   * Shows the version held while writes of its block were under way; whether it did. Not where a
   * newer one is shown (what was held is word that came late), nor where the block is gone.
   */
  #showHeld(held: T | undefined): boolean {
    const shown = held && this.#ways.shown(held.id);
    if (!shown || shown.updatedAt > held.updatedAt) return false;
    this.#ways.show(this.over(held));
    return true;
  }
}

/** A thing as the values a patch of it names (`InverseValues`). */
type AsPatch<T> = (thing: T) => Record<string, unknown>;

/**
 * `send`'s answer, or, when it was lost, what `read` finds if it holds the
 * write: every value of `patch` that is still the write's on the screen
 * (`own`: no later change replaced it, whatever value that change shows)
 * is stored. A value a later change replaced is not asked for: that change
 * may have been stored over it before the reading. What `held` says holds the
 * write is its answer whatever its values.
 */
async function answeredOrStored<T>(
  patch: object,
  values: InverseValues,
  as: AsPatch<T>,
  ways: {
    send: () => Promise<T>;
    read: () => Promise<T | undefined>;
    own: (key: string) => boolean;
    held?: (stored: T) => boolean;
  },
): Promise<T> {
  try {
    return await ways.send();
  } catch (error) {
    if (!isBackendError(error) || error.status !== 0) throw error;
    // dropped: unread, the write's own error is thrown on the next line
    const stored = await ways.read().catch(() => undefined);
    if (stored === undefined) throw error;
    if (ways.held?.(stored)) return stored;
    const storedValues = values.read(as(stored));
    for (const [key, value] of values.read(patch as Record<string, unknown>)) {
      if (ways.own(key) && !sameValue(storedValues.get(key), value)) {
        throw error;
      }
    }
    return stored;
  }
}

function patchBoardOrStored(
  store: BoardStore,
  patch: ContainerPatch,
  own: (key: string) => boolean,
): Promise<Container> {
  const { backend } = store.workspace;
  return answeredOrStored(
    patch,
    propertyValues,
    (board: Container) => ({
      ...board,
      updatedProperties: board.properties,
      updatedCardProperties: board.cardProperties,
    }),
    {
      send: () => backend.patchContainer(store.boardId, patch),
      read: () => backend.container(store.boardId).then(containerOnly),
      own,
    },
  );
}

function patchCardOrStored(
  store: BoardStore,
  cardId: string,
  patch: CardPatch,
  own: (key: string) => boolean,
  telling?: CardTelling,
): Promise<CardSummary> {
  const { backend } = store.workspace;
  // As shown when sent: the write's values on the card as the server last sent it.
  const before = store.card(cardId);
  return answeredOrStored(
    patch,
    propertyValues,
    (card: CardSummary) => ({
      parentId: card.parentId,
      title: card.title,
      icon: card.fields.icon,
      recurrence: card.fields.recurrence ?? null,
      updatedProperties: card.fields.properties,
    }),
    {
      send: () => backend.patchCard(store.boardId, cardId, patch, telling),
      read: async () => {
        // Its reactions are the open card's, read with it there.
        const {
          body: _body,
          reactions: _reactions,
          ...card
        } = await backend.card(store.boardId, cardId);
        return card;
      },
      own,
      held: (card) =>
        storedAsAdvance(store.board, before, card, patch, reckoningOf(store.workspace.settings)),
    },
  );
}

function patchViewOrStored(
  store: BoardStore,
  viewId: string,
  patch: BlockPatch,
  own: (key: string) => boolean,
): Promise<BoardView> {
  const { backend } = store.workspace;
  return answeredOrStored(
    patch,
    viewValues,
    (view: BoardView) => ({ title: view.title, updatedFields: view.fields }),
    {
      send: () => backend.patchView(store.boardId, viewId, patch),
      read: async () => (await backend.views(store.boardId)).find((view) => view.id === viewId),
      own,
    },
  );
}

/** The writes of the cards of `store`: shown at once, answered into its list and its open card. */
export function cardWritesOf(store: BoardStore): BlockWrites<CardSummary, CardPatch> {
  return new BlockWrites('updatedProperties', 'deletedProperties', {
    shown: (cardId: string) => store.card(cardId),
    apply: applyCardPatch<CardSummary>,
    show: (card: CardSummary) => (store.cards = put(store.cards, card)),
    answered: (card: CardSummary) => {
      store.cards = take(store.cards, card);
      store.openCard?.cardChanged(card);
    },
    // An ordinary write tells nothing: a quiet one, or one sent again, says so.
    send: (
      cardId: string,
      patch: CardPatch,
      own: (key: string) => boolean,
      quiet: boolean,
      account?: string,
    ) =>
      patchCardOrStored(
        store,
        cardId,
        patch,
        own,
        quiet || account ? { quiet, account } : undefined,
      ),
    kept: store.workspace.keptSaves,
  });
}

/** The writes of the views of `store`: shown at once, answered into its list. */
export function viewWritesOf(store: BoardStore): BlockWrites<BoardView, BlockPatch> {
  return new BlockWrites<BoardView, BlockPatch>('updatedFields', 'deletedFields', {
    shown: (viewId) => store.view(viewId),
    apply: applyViewPatch,
    show: (view) => (store.views = put(store.views, view)),
    answered: (view) => (store.views = take(store.views, view)),
    send: (viewId, patch, own) => patchViewOrStored(store, viewId, patch, own),
  });
}
