/**
 * The writes of a board, its cards and its views. A refused write restores
 * only its own optimistic values: what was changed over it stays. What is
 * sent is a copy (inverses are corrected while requests wait).
 * One whose answer was lost is read again before it is taken for refused
 * (`board-writes-sent.ts`).
 */
import type { BlockPatch, BoardView, Container, ContainerPatch } from '../logic/wire.ts';

import type { CardPatch, CardSummary } from './backend.ts';
import type { BoardStore } from './board.svelte.ts';
import {
  patchBoardOrStored,
  patchCardOrStored,
  patchViewOrStored,
  propertyValues,
} from './board-writes-sent.ts';
import { InverseValues, sameValue } from './inverse-values.ts';
import { Inverses } from './inverses.ts';
import { KeptFields, type KeptValue } from './kept-fields.ts';
import type { KeptSaves } from './kept-saves.svelte.ts';
import { applyContainerPatch, applyCardPatch, applyViewPatch } from './patches.ts';
import { keepsWhatWasWritten } from './problems.ts';
import { PendingWrites, put, take } from './write.ts';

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
        const current = answer ? shown : takenBack(shown, written, restore);
        host.board = latest && latest.updatedAt >= current.updatedAt ? latest : current;
      }
    }
  }
}

/**
 * `shown` without what a refused write (`written`) still shows of its own: that is as `restore`
 * has it. Changes outside its writer may have replaced a value too: that one stays.
 */
function takenBack(shown: Container, written: ContainerPatch, restore: ContainerPatch): Container {
  const failed = propertyValues.read(written as Record<string, unknown>);
  const own: Record<string, unknown> = {};
  for (const [field, value] of propertyValues.read(restore as Record<string, unknown>)) {
    const again: Record<string, unknown> = {};
    propertyValues.put(again, field, failed.get(field));
    if (sameValue(applyContainerPatch(shown, again), shown)) propertyValues.put(own, field, value);
  }
  return applyContainerPatch(shown, own);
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
  /** The blocks told of again, while writes of them are under way, after they had gone. */
  readonly #back = new Set<string>();

  /** `updated` and `deleted` name the map of values a patch sets and the list it clears. */
  constructor(updated: string, deleted: string, ways: BlockWays<T, P>) {
    this.#inverses = new Inverses(updated, deleted);
    this.#values = new InverseValues(updated, deleted);
    this.#ways = ways;
  }

  /** A version from the backend: true to show it now (`over`), false while writes of it are under way. */
  receive(block: T): boolean {
    if (this.#pending.receive(block)) return true;
    if (!this.#ways.shown(block.id)) this.#back.add(block.id);
    return false;
  }

  /** The blocks of `ids` were deleted: what was told of them until now is not shown any more. */
  deleted(ids: Iterable<string>): void {
    for (const id of ids) this.#back.delete(id);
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
    const from = this.#ways.shown(id)?.updatedAt;
    this.#values.put(patch, field, value);
    this.#fields.under(id, [field], order);
    this.#pending.begin(id);
    try {
      const answer = await this.#ways.send(id, patch as P, () => true, quiet, account);
      this.#fields.stored(id, [field], order);
      const latest = this.#ended(id, answer);
      if (latest) this.#ways.answered(this.over(latest));
      this.#settled(id);
      return true;
    } catch (error) {
      const latest = this.#ended(id);
      this.#fields.ended(id, [field], order, new Map([[field, value]]), quiet);
      this.#showUnstored(id, from, latest);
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
      const latest = this.#ended(id, answer);
      if (latest) ways.answered(this.over(latest));
      this.#settled(id);
    } catch (error) {
      const latest = this.#ended(id);
      const isKept = this.refused(id, written, order, error, quiet);
      this.#showUnstored(id, current.updatedAt, latest, isKept ? undefined : restore);
      if (!isKept) throw error;
    }
  }

  /**
   * A write of `id` came back (`PendingWrites.end`): the version to show now, if any. None of a
   * block that is gone, unless it was told of since: that is as it was before it went.
   */
  #ended(id: string, answer?: T): T | undefined {
    const latest = this.#pending.end(id, answer);
    if (!latest) return undefined;
    const isBack = this.#back.delete(id);
    return isBack || this.#ways.shown(id) ? latest : undefined;
  }

  /**
   * Shows a block once a write of it, made over the version `from`, was not stored: as it was
   * told of meanwhile (`held`), unless a newer version is shown. What the write changed is taken
   * back (`restore`; none of a kept one) in the version it was made over alone. Another came on
   * screen past `receive`, as the server has it: a value like the write's is not the write's.
   */
  #showUnstored(id: string, from: number | undefined, held: T | undefined, restore?: P): void {
    const ways = this.#ways;
    const shown = ways.shown(id);
    if (held && (!shown || shown.updatedAt <= held.updatedAt)) ways.show(this.over(held));
    else if (shown && shown.updatedAt !== from) ways.show(this.over(shown));
    else if (shown && restore) ways.show(this.over(ways.apply(shown, restore)));
  }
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
