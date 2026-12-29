/**
 * What is kept on this browser, and for how long (`OfflineVault`): the copies of what was
 * read last, a bounded number of each kind and the one used longest ago given up first;
 * and the queue of the changes that wait, which is never cut: a change it has no room
 * for is refused, for its maker to be told.
 *
 * Where the browser gives no storage, the copies are kept in the page's memory, and no
 * change is taken: it would be lost with the page after its maker was told it is kept.
 */
import type { FsrsCardList, FsrsCardView, FsrsRating } from '../state/fsrs-types.ts';
import {
  within,
  type ChangeWaiting,
  type CopyKind,
  type CopyPlace,
  type LetGo,
  type OfflineCopies,
  type OfflineVault,
  type ReviewWaiting,
} from '../state/offline.svelte.ts';

import { openIdbTables } from './idb-tables.ts';
import { sendInOrder, type SendChange } from './replay.ts';
import { reviewedHere } from './review-here.ts';
import {
  COPY_KINDS,
  memoryTables,
  type CopyKey,
  type QueueRow,
  type Tables,
  type Transaction,
} from './tables.ts';

/** How many copies of each kind an owner has; of decks, one for each workspace. */
export const MAX_COPIES: Readonly<Record<CopyKind, number>> = {
  wikiPages: 60,
  tripSnapshots: 15,
  tripNotes: 60,
  readerArticles: 50,
  fsrsDecks: Infinity,
};
export const MAX_DECK_CARDS = 400;
export const MAX_WAITING = 200;
/** The longest copy, in characters of its JSON: a page or an article past it is not kept, a deck in part. */
export const MAX_COPY_LENGTH = 1_000_000;
/** How long the browser has to open its database: one that never does would keep a failed read waiting. */
export const OPENED_WITHIN_MS = 3000;

const RATINGS = { again: 1, hard: 2, good: 3, easy: 4 } as const satisfies Record<
  FsrsRating,
  ReviewWaiting['rating']
>;

function placeOf(kind: CopyKind, [, workspaceId, ...ids]: CopyKey): CopyPlace {
  return { kind, workspaceId, ids };
}

/** A copy as it was written: this browser's own, under this version of the database. */
const readCopy = <K extends CopyKind>(_kind: K, json: string): OfflineCopies[K] =>
  JSON.parse(json) as OfflineCopies[K];

export class Vault implements OfflineVault {
  readonly #tables: Tables;
  readonly #ownerId: string;
  readonly #newRun: () => SendChange;
  readonly #now: () => number;

  /** `newRun` gives what sends the changes of one run (`send`). */
  constructor(
    tables: Tables,
    ownerId: string,
    newRun: () => SendChange,
    now: () => number = () => Date.now(),
  ) {
    this.#tables = tables;
    this.#ownerId = ownerId;
    this.#newRun = newRun;
    this.#now = now;
  }

  /** What `act` came to; undefined where the storage refused it: it is full, or was closed. */
  async #run<T>(act: (tx: Transaction) => Promise<T>): Promise<T | undefined> {
    try {
      return await this.#tables.run(act);
    } catch (error) {
      if (error instanceof DOMException) return undefined;
      throw error;
    }
  }

  /** As `#run`, for what only writes: whether it was written. */
  async #write(act: (tx: Transaction) => Promise<unknown>): Promise<boolean> {
    return (await this.#run(async (tx) => (await act(tx), true))) ?? false;
  }

  #key(place: CopyPlace): CopyKey {
    return [this.#ownerId, place.workspaceId, ...place.ids];
  }

  async #own(tx: Transaction): Promise<QueueRow[]> {
    return (await tx.queue()).filter((row) => row.ownerId === this.#ownerId);
  }

  async keep<K extends CopyKind>(place: CopyPlace<K>, value: OfflineCopies[K]): Promise<boolean> {
    const key = this.#key(place);
    const kept = await this.#run(async (tx) => {
      const before = await tx.copy(place.kind, key);
      const json = JSON.stringify(
        place.kind === 'fsrsDecks'
          ? await this.#deckToKeep(tx, value as FsrsCardList, place.workspaceId, before?.json)
          : value,
      );
      if (json.length > MAX_COPY_LENGTH) {
        await tx.deleteCopy(place.kind, key);
        return false;
      }
      const now = this.#now();
      const read = before?.progress === undefined ? {} : { progress: before.progress };
      await tx.putCopy(place.kind, key, {
        ownerId: this.#ownerId,
        json,
        savedAt: now,
        usedAt: now,
        ...read,
      });
      const keys = await tx.copyKeysByUse(place.kind, this.#ownerId);
      for (const old of keys.slice(0, Math.max(0, keys.length - MAX_COPIES[place.kind]))) {
        await tx.deleteCopy(place.kind, old);
      }
      return true;
    });
    return kept ?? false;
  }

  /** The cards of the workspace with a review that waits: the server has them as they were before it. */
  async #cardsWaiting(tx: Transaction, workspaceId: string): Promise<ReadonlySet<string>> {
    return new Set(
      (await this.#own(tx)).flatMap(({ change }) =>
        change.kind === 'fsrs_review' && change.workspaceId === workspaceId ? [change.cardId] : [],
      ),
    );
  }

  /** The deck as the server has it, as much as one copy holds, but the cards whose review waits as they are here. */
  async #deckToKeep(
    tx: Transaction,
    deck: FsrsCardList,
    workspaceId: string,
    before: string | undefined,
  ): Promise<FsrsCardList> {
    const waiting = await this.#cardsWaiting(tx, workspaceId);
    const here = before === undefined ? [] : readCopy('fsrsDecks', before).cards;
    const cards = [
      ...here.filter((card) => waiting.has(card.id)),
      ...deck.cards.filter((card) => !waiting.has(card.id)),
    ].slice(0, MAX_DECK_CARDS);
    let length = JSON.stringify({ ...deck, cards: [] }).length;
    const past = cards.findIndex((card) => {
      length += JSON.stringify(card).length + 1;
      return length > MAX_COPY_LENGTH;
    });
    return { ...deck, cards: past < 0 ? cards : cards.slice(0, past) };
  }

  async copy<K extends CopyKind>(
    place: CopyPlace<K>,
  ): Promise<{ value: OfflineCopies[K]; savedAt: number } | undefined> {
    const key = this.#key(place);
    const row = await this.#run((tx) => tx.copy(place.kind, key));
    if (!row) return undefined;
    // Apart from the reading: a storage too full to note the use still gives the copy.
    await this.#write(async (tx) => {
      const now = await tx.copy(place.kind, key);
      if (now) await tx.putCopy(place.kind, key, { ...now, usedAt: this.#now() });
    });
    return { value: readCopy(place.kind, row.json), savedAt: row.savedAt };
  }

  async #forget(tx: Transaction, gone: (key: CopyKey, kind: CopyKind) => boolean): Promise<void> {
    for (const kind of COPY_KINDS) {
      for (const key of await tx.copyKeys(kind))
        if (gone(key, kind)) await tx.deleteCopy(kind, key);
    }
  }

  forget(gone: (place: CopyPlace) => boolean): Promise<LetGo> {
    return this.#run(async (tx) => {
      await this.#forget(tx, (key, kind) => gone(placeOf(kind, key)));
      return [];
    });
  }

  /** Lets go of the copies and of the changes that wait, of the owners and workspaces `lost` says. */
  #lose(lost: (ownerId: string, workspaceId: string) => boolean): Promise<LetGo> {
    return this.#run(async (tx) => {
      await this.#forget(tx, ([ownerId, workspaceId]) => lost(ownerId, workspaceId));
      const rows = (await tx.queue()).filter((row) => lost(row.ownerId, row.change.workspaceId));
      for (const { id } of rows) await tx.deleteFromQueue(id);
      return rows.flatMap((row) => (row.ownerId === this.#ownerId ? [row.change] : []));
    });
  }

  prune(workspaces: ReadonlySet<string>): Promise<LetGo> {
    return this.#lose(
      (ownerId, workspaceId) => ownerId !== this.#ownerId || !workspaces.has(workspaceId),
    );
  }

  async waiting(): Promise<readonly ChangeWaiting[]> {
    return (await this.#run((tx) => this.#own(tx)))?.map((row) => row.change) ?? [];
  }

  /** Whether the queue takes one more change: it outlives the page, and is not full. */
  async #room(tx: Transaction): Promise<boolean> {
    return this.#tables.lasting && (await this.#own(tx)).length < MAX_WAITING;
  }

  /** Changes the copy of `place` by `change`, where there is one. */
  async #changeCopy<K extends CopyKind>(
    tx: Transaction,
    place: CopyPlace<K>,
    change: (value: OfflineCopies[K]) => OfflineCopies[K],
  ): Promise<void> {
    const row = await tx.copy(place.kind, this.#key(place));
    if (!row) return;
    const json = JSON.stringify(change(readCopy(place.kind, row.json)));
    await tx.putCopy(place.kind, this.#key(place), { ...row, json });
  }

  /** Puts `card` in the place of the one kept, or what `taken` makes of that one. */
  #putCard(
    tx: Transaction,
    card: FsrsCardView,
    taken: (kept: FsrsCardView) => FsrsCardView = () => card,
  ): Promise<void> {
    const place = { kind: 'fsrsDecks', workspaceId: card.workspaceId, ids: [] } as const;
    return this.#changeCopy(tx, place, (deck) => ({
      ...deck,
      cards: deck.cards.map((one) => (one.id === card.id ? taken(one) : one)),
    }));
  }

  /**
   * Takes the card as the server has it in. Of one with a review that still waits, only what
   * its reader writes: the next review is told from those the server has by how often the
   * card was reviewed here.
   */
  async #takeCard(tx: Transaction, card: FsrsCardView): Promise<void> {
    const { front, back, clozeIndex, tags, updatedAt } = card;
    const waits = (await this.#cardsWaiting(tx, card.workspaceId)).has(card.id);
    const reworded = (kept: FsrsCardView): FsrsCardView => ({
      ...kept,
      ...{ front, back, clozeIndex, tags, updatedAt },
    });
    await this.#putCard(tx, card, waits ? reworded : undefined);
  }

  reviewLater(workspaceId: string, cardId: string, rating: FsrsRating) {
    const key = this.#key({ kind: 'fsrsDecks', workspaceId, ids: [] });
    return this.#run(async (tx) => {
      const row = await tx.copy('fsrsDecks', key);
      const card = row && readCopy('fsrsDecks', row.json).cards.find((one) => one.id === cardId);
      if (!card || !(await this.#room(tx))) return undefined;
      const reviewed = reviewedHere(card, rating, this.#now());
      const again = (await this.#cardsWaiting(tx, workspaceId)).has(cardId);
      await this.#putCard(tx, reviewed.card);
      await tx.addToQueue({
        ownerId: this.#ownerId,
        change: {
          kind: 'fsrs_review',
          workspaceId,
          cardId,
          rating: RATINGS[rating],
          reps: card.reps,
          dueAt: again ? null : card.dueAt,
          reviewedAt: reviewed.log.reviewedAt,
        },
      });
      return reviewed;
    });
  }

  keepCard(card: FsrsCardView): Promise<boolean> {
    return this.#write((tx) => this.#takeCard(tx, card));
  }

  /** The article's change that waits: there is one at most, as a later one is taken into it. */
  async #reading(tx: Transaction, workspaceId: string, itemId: string) {
    for (const row of await this.#own(tx)) {
      const { change } = row;
      if (change.kind !== 'reader_progress' || change.workspaceId !== workspaceId) continue;
      if (change.itemId === itemId) return { ...row, change };
    }
    return undefined;
  }

  readLater(workspaceId: string, itemId: string, isRead: boolean) {
    const place = { kind: 'readerArticles', workspaceId, ids: [itemId] } as const;
    return this.#run(async (tx) => {
      const row = await tx.copy(place.kind, this.#key(place));
      const before = await this.#reading(tx, workspaceId, itemId);
      if (!row || (!before && !(await this.#room(tx)))) return undefined;
      const change = {
        kind: 'reader_progress',
        workspaceId,
        itemId,
        progress: row.progress ?? 0,
        isRead,
        updatedAt: this.#now(),
      } as const;
      if (before) await tx.putInQueue({ ...before, change });
      else await tx.addToQueue({ ownerId: this.#ownerId, change });
      const { item } = readCopy('readerArticles', row.json);
      const read = { ...item, isRead };
      await this.#changeCopy(tx, place, (detail) => ({ ...detail, item: read }));
      return read;
    });
  }

  keepItem(
    item: OfflineCopies['readerArticles']['item'],
    markedAt: number | undefined,
  ): Promise<boolean> {
    const place = {
      kind: 'readerArticles',
      workspaceId: item.workspaceId,
      ids: [item.id],
    } as const;
    return this.#write(async (tx) => {
      const waiting = await this.#reading(tx, item.workspaceId, item.id);
      // One marked after the server was told still waits to be sent: this answer is older.
      const over = waiting && markedAt !== undefined && waiting.change.updatedAt <= markedAt;
      if (over) await tx.deleteFromQueue(waiting.id);
      const isRead = waiting && !over ? waiting.change.isRead : item.isRead;
      await this.#changeCopy(tx, place, (detail) => ({ ...detail, item: { ...item, isRead } }));
    });
  }

  progress(workspaceId: string, itemId: string): Promise<number | undefined> {
    const key = this.#key({ kind: 'readerArticles', workspaceId, ids: [itemId] });
    return this.#run(async (tx) => (await tx.copy('readerArticles', key))?.progress);
  }

  keepProgress(workspaceId: string, itemId: string, progress: number): Promise<boolean> {
    const key = this.#key({ kind: 'readerArticles', workspaceId, ids: [itemId] });
    return this.#write(async (tx) => {
      const row = await tx.copy('readerArticles', key);
      if (row) await tx.putCopy('readerArticles', key, { ...row, progress });
      const waiting = await this.#reading(tx, workspaceId, itemId);
      if (!waiting) return;
      const change = { ...waiting.change, progress };
      await tx.putInQueue({ ...waiting, change });
    });
  }

  async send() {
    if (!this.#tables.lasting) return undefined;
    return sendInOrder(
      {
        first: () => this.#run(async (tx) => (await this.#own(tx))[0]),
        // What was changed while it was on its way is sent again, as it is now.
        done: ({ id, change }, card) =>
          this.#write(async (tx) => {
            const now = (await this.#own(tx)).find((row) => row.id === id);
            if (now && JSON.stringify(now.change) === JSON.stringify(change)) {
              await tx.deleteFromQueue(id);
            }
            if (card) await this.#takeCard(tx, card);
          }),
        leave: (closed) => this.#lose((_ownerId, workspaceId) => workspaceId === closed),
      },
      this.#newRun(),
    );
  }

  close(): void {
    this.#tables.close();
  }
}

/** Opens what is kept for `ownerId`: in the browser's storage, or in memory where it gives none. */
export async function openVault(
  ownerId: string,
  closed: () => void,
  newRun: () => SendChange,
): Promise<OfflineVault> {
  const opening = openIdbTables(closed);
  let tables: Tables;
  try {
    const opened = await within(opening, OPENED_WITHIN_MS);
    // Opened after all, it is let go of at once: held, it could not be deleted.
    if (!opened) {
      const letGo = (late: Tables): void => {
        late.close();
      };
      void opening.then(letGo, console.error);
    }
    tables = opened ?? memoryTables();
  } catch {
    // Blocked, private, or full: whatever the reason, the page works as without a copy.
    tables = memoryTables();
  }
  return new Vault(tables, ownerId, newRun);
}
