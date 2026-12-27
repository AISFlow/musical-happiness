/**
 * What this browser keeps of the reader's shared workspaces for when the connection
 * drops (`Backend.offline`): copies of the pages, trips, articles and due flashcards
 * read last, and the two kinds of change that wait for it, a flashcard's review and
 * how far an article was read.
 *
 * Here is what the page holds at all times: whose it is, which workspaces may be kept,
 * what to show, and the wipe. The storage itself (`lib/offline`) is fetched once
 * somebody is signed in, and everything written goes through it.
 *
 * Only what `canCacheWorkspace` lets is kept: nothing of a personal space, so nothing
 * of a diary, whose requests do not know of this either. All of it goes when the
 * session ends, on signing out, and for another account.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { FsrsCardList, FsrsCardView, FsrsRating, ReviewedFsrsCard } from './fsrs-types.ts';
import { anotherAccount, isBackendError } from './problems.ts';
import type { WithReactions } from './reaction-types.ts';
import type { ReaderItem, ReaderItemDetail } from './reader-types.ts';
import type { TripNoteDetail, TripSnapshot } from './trip-types.ts';
import type { WikiPageDetail } from './wiki-types.ts';
import type { WorkspaceInfo } from './workspace-types.ts';

/**
 * The database of the copies and of the changes that wait. What is kept is read back
 * as the types below say: a change of one of them takes another name here, and the
 * old name into `deleteOfflineDatabase`.
 */
export const OFFLINE_DATABASE = 'fvoci-offline-v1';

/** What is kept a copy of, by the store it is in. */
export interface OfflineCopies {
  wikiPages: WithReactions<WikiPageDetail>;
  tripSnapshots: TripSnapshot;
  /** The texts of a trip's notes, which its snapshot only lists. */
  tripNotes: TripNoteDetail;
  readerArticles: ReaderItemDetail;
  fsrsDecks: FsrsCardList;
}
export type CopyKind = keyof OfflineCopies;

/** Where a copy is from: the page's wiki and page, the trip (and its note), the article; a workspace has one deck. */
export interface CopyPlace<K extends CopyKind = CopyKind> {
  kind: K;
  workspaceId: string;
  ids: readonly string[];
}

/** A review given without a connection. */
export interface ReviewWaiting {
  kind: 'fsrs_review';
  workspaceId: string;
  cardId: string;
  /** 1 to 4: again, hard, good, easy. */
  rating: 1 | 2 | 3 | 4;
  /** How often the card had been reviewed before: the server's count tells whether it has this one. */
  reps: number;
  reviewedAt: number;
}

/** An article read without a connection. */
export interface ReadingWaiting {
  kind: 'reader_progress';
  workspaceId: string;
  itemId: string;
  /** How far it was read, 0 to 1: kept on this device, as the server takes no such thing. */
  progress: number;
  isRead: boolean;
  updatedAt: number;
}

export type ChangeWaiting = ReviewWaiting | ReadingWaiting;

/** What came of sending what waited. */
export interface OfflineSent {
  sent: number;
  /** Refused for good by the server, and given up. */
  refused: readonly ChangeWaiting[];
  /** The refusals that say the session, or a workspace, is closed (401). */
  closed: readonly unknown[];
}

/** The storage, fetched on demand (`lib/offline/vault.ts`). What it answers says whether it kept a thing. */
export interface OfflineVault {
  keep<K extends CopyKind>(place: CopyPlace<K>, value: OfflineCopies[K]): Promise<boolean>;
  copy<K extends CopyKind>(
    place: CopyPlace<K>,
  ): Promise<{ value: OfflineCopies[K]; savedAt: number } | undefined>;
  /** Lets go of the copies `gone` says are of something the reader has no more. */
  forget(gone: (place: CopyPlace) => boolean): Promise<boolean>;
  /** Lets go of all but what is the owner's in `workspaces`. */
  prune(workspaces: ReadonlySet<string>): Promise<boolean>;
  waiting(): Promise<readonly ChangeWaiting[]>;
  /** Takes a review into the deck kept and the queue; nothing where it could not be kept. */
  reviewLater(
    workspaceId: string,
    cardId: string,
    rating: FsrsRating,
  ): Promise<ReviewedFsrsCard | undefined>;
  /** The card as the server has it now, in the deck kept. */
  keepCard(card: FsrsCardView): Promise<boolean>;
  readLater(workspaceId: string, itemId: string, isRead: boolean): Promise<ReaderItem | undefined>;
  /** The article's marks as the server has them now; `read`, it was just told whether it is read. */
  keepItem(item: ReaderItem, read: boolean): Promise<boolean>;
  progress(workspaceId: string, itemId: string): Promise<number | undefined>;
  keepProgress(workspaceId: string, itemId: string, progress: number): Promise<boolean>;
  /** Sends what waits, one by one in order; undefined while another tab does, or where nothing can wait. */
  send(): Promise<OfflineSent | undefined>;
  close(): void;
}

/** Opens the storage for `ownerId`; `closed` is called when another tab wiped it. */
export type OpenVault = (ownerId: string, closed: () => void) => Promise<OfflineVault>;

/**
 * Whether anything of a workspace may be kept on this browser: only of one the server says
 * is shared, so never of a personal space (`isOwnSpace`), and of none that is closed to
 * this session until its reader signs in to it.
 */
export function canCacheWorkspace(workspace: WorkspaceInfo): boolean {
  return workspace.kind === 'shared' && !workspace.ssoRequired && !workspace.passwordRequired;
}

/** A set nothing on the screen follows. */
const plainSet = <T>(values?: Iterable<T>): Set<T> => new Set(values);

/** Whether `one` is what `place` names, or a note of the trip it names. */
const isUnder = (one: CopyPlace, { kind, workspaceId, ids }: CopyPlace): boolean =>
  (one.kind === kind || (one.kind === 'tripNotes' && kind === 'tripSnapshots')) &&
  one.workspaceId === workspaceId &&
  ids.every((id, at) => one.ids[at] === id);

/** Whether `error` is no answer of the server: the request, or its answer, was lost on the way. */
export function isUnreached(error: unknown): boolean {
  return !isBackendError(error) || error.status === 0;
}

/**
 * Deletes the database, also where the storage was never fetched on this visit. Settles
 * once it is gone, or once it will be as soon as another tab lets go of it.
 */
export function deleteOfflineDatabase(): Promise<void> {
  return new Promise((settle) => {
    const done = (): void => {
      settle();
    };
    try {
      const request = indexedDB.deleteDatabase(OFFLINE_DATABASE);
      [request.onsuccess, request.onerror, request.onblocked] = [done, done, done];
    } catch {
      // A browser without this storage, or one that refuses it, has kept nothing.
      done();
    }
  });
}

export class Offline {
  /** When the copy now shown in place of an answer was saved, by the page, trip, article or workspace. */
  readonly copies = new SvelteMap<string, number>();
  waiting = $state.raw<readonly ChangeWaiting[]>([]);
  /** Changes the server refused for good, until the reader has read that they were given up. */
  refused = $state.raw<readonly ChangeWaiting[]>([]);
  /** Turned when the server has more than what is shown here: changes sent, or a connection back. */
  synced = $state(0);

  readonly #open: OpenVault;
  #owner: string | undefined;
  #allowed: ReadonlySet<string> = plainSet();
  /** Another one after each wipe: what began before finds its own gone, and writes nothing. */
  #vault: Promise<OfflineVault | undefined> | undefined;
  #sending: Promise<void> | undefined;

  constructor(open: OpenVault) {
    this.#open = open;
  }

  /**
   * Who is signed in and the workspaces they have, as the server just said: nothing is
   * kept or read before, and what is not of them goes.
   */
  async session(ownerId: string, workspaces: readonly WorkspaceInfo[]): Promise<void> {
    const allowed = plainSet(workspaces.filter(canCacheWorkspace).map((one) => one.id));
    if (allowed.size === 0) {
      await this.wipe();
      return;
    }
    // Not waited for: the browser opens the database only after it has deleted it.
    if (this.#owner !== undefined && this.#owner !== ownerId) void this.wipe();
    [this.#owner, this.#allowed] = [ownerId, allowed];
    this.#vault ??= this.#opened(ownerId);
    const vault = this.#vault;
    await (await vault)?.prune(allowed);
    await this.#recount(vault);
  }

  /** Workspaces the reader has no more, or that are closed to this session: what is of them goes. */
  leave(workspaceIds: Iterable<string>): void {
    const lost = plainSet(workspaceIds);
    const allowed = plainSet([...this.#allowed].filter((id) => !lost.has(id)));
    if (allowed.size === this.#allowed.size) return;
    this.#allowed = allowed;
    const vault = this.#vault;
    void vault?.then((opened) => opened?.prune(allowed)).then(() => this.#recount(vault));
  }

  #opened(ownerId: string): Promise<OfflineVault | undefined> {
    const vault = this.#open(ownerId, () => {
      if (this.#vault === vault) this.#letGo();
    }).catch((error: unknown) => {
      // The code of the storage did not come: the page goes on without, until the next session.
      console.error(error);
      if (this.#vault === vault) this.#vault = undefined;
      return undefined;
    });
    return vault;
  }

  #letGo(): void {
    [this.#vault, this.#owner, this.#allowed] = [undefined, undefined, plainSet()];
    [this.waiting, this.refused] = [[], []];
    this.copies.clear();
  }

  /** Everything goes, at once: the session is over, or another account's. */
  async wipe(): Promise<void> {
    const vault = this.#vault;
    this.#letGo();
    // Not waited for: the database is deleted whether or not the storage's code ever comes.
    void vault?.then((opened) => opened?.close());
    await deleteOfflineDatabase();
  }

  /** The storage, if something of `workspaceId` may be kept in it. */
  #vaultFor(workspaceId: string): Promise<OfflineVault | undefined> | undefined {
    return this.#allowed.has(workspaceId) ? this.#vault : undefined;
  }

  /** Runs `act` on the storage as it was when `vault` was taken, or not at all. */
  async #with<T>(
    vault: Promise<OfflineVault | undefined> | undefined,
    workspaceId: string,
    act: (vault: OfflineVault) => Promise<T>,
  ): Promise<T | undefined> {
    const opened = await vault;
    // Wiped, or the workspace lost, while the answer was on its way.
    if (!opened || this.#vaultFor(workspaceId) !== vault) return undefined;
    return act(opened);
  }

  async #recount(vault: Promise<OfflineVault | undefined> | undefined): Promise<void> {
    const waiting = await (await vault)?.waiting();
    if (waiting && this.#vault === vault) this.waiting = waiting;
  }

  /**
   * What `ask` answers, a copy of it kept; where no answer came, the copy kept last.
   * What the server refuses (403, 404) is kept no longer.
   */
  async read<K extends CopyKind>(
    place: CopyPlace<K>,
    ask: () => Promise<OfflineCopies[K]>,
    signal?: AbortSignal,
  ): Promise<OfflineCopies[K]> {
    const { workspaceId } = place;
    const vault = this.#vaultFor(workspaceId);
    const shown = place.ids.at(-1) ?? workspaceId;
    try {
      const value = await ask();
      this.copies.delete(shown);
      void this.#with(vault, workspaceId, (opened) => opened.keep(place, value));
      return value;
    } catch (error) {
      if (signal?.aborted) throw error;
      if (isBackendError(error) && (error.status === 403 || error.status === 404)) {
        this.copies.delete(shown);
        void this.#with(vault, workspaceId, (opened) =>
          opened.forget((one) => isUnder(one, place)),
        );
      }
      if (!isUnreached(error)) throw error;
      const kept = await this.#with(vault, workspaceId, (opened) => opened.copy(place));
      if (!kept || signal?.aborted || this.#vaultFor(workspaceId) !== vault) throw error;
      if (!isBackendError(error)) console.error(error);
      this.copies.set(shown, kept.savedAt);
      return kept.value;
    }
  }

  /** The cards of `workspaceId` whose review waits: the server still lists them as they were. */
  reviewed(workspaceId: string): ReadonlySet<string> {
    return plainSet(
      this.waiting.flatMap((one) =>
        one.kind === 'fsrs_review' && one.workspaceId === workspaceId ? [one.cardId] : [],
      ),
    );
  }

  async #later<T>(
    workspaceId: string,
    act: (vault: OfflineVault) => Promise<T | undefined>,
  ): Promise<T | undefined> {
    const vault = this.#vaultFor(workspaceId);
    const taken = await this.#with(vault, workspaceId, act);
    if (taken !== undefined) await this.#recount(vault);
    return taken;
  }

  reviewLater(
    workspaceId: string,
    cardId: string,
    rating: FsrsRating,
  ): Promise<ReviewedFsrsCard | undefined> {
    return this.#later(workspaceId, (vault) => vault.reviewLater(workspaceId, cardId, rating));
  }

  readLater(workspaceId: string, itemId: string, isRead: boolean): Promise<ReaderItem | undefined> {
    return this.#later(workspaceId, (vault) => vault.readLater(workspaceId, itemId, isRead));
  }

  keepCard(card: FsrsCardView): void {
    void this.#later(card.workspaceId, (vault) => vault.keepCard(card));
  }

  keepItem(item: ReaderItem, read: boolean): void {
    void this.#later(item.workspaceId, (vault) => vault.keepItem(item, read));
  }

  progress(workspaceId: string, itemId: string): Promise<number | undefined> {
    return this.#with(this.#vaultFor(workspaceId), workspaceId, (vault) =>
      vault.progress(workspaceId, itemId),
    );
  }

  keepProgress(workspaceId: string, itemId: string, progress: number): void {
    void this.#with(this.#vaultFor(workspaceId), workspaceId, (vault) =>
      vault.keepProgress(workspaceId, itemId, progress),
    );
  }

  /** The reader has no more access to the containers `gone` names, by the workspace of each. */
  forgetContainers(gone: (containerId: string, workspaceId: string) => boolean): void {
    void this.#vault?.then((vault) =>
      vault?.forget(
        ({ kind, workspaceId, ids: [containerId = ''] }) =>
          kind !== 'readerArticles' && kind !== 'fsrsDecks' && gone(containerId, workspaceId),
      ),
    );
  }

  /**
   * Sends what waits: one run at a time, in order. `ends` is told each refusal that says
   * the session or a workspace is closed; `back` that the connection has just returned:
   * a run that goes on may have found none yet, so another comes after it.
   */
  send(ends: (error: unknown) => void, back = false): Promise<void> {
    const before = this.#sending;
    if (before && !back) return before;
    const run = (): Promise<void> => this.#send(ends, back);
    const sending = (before ? before.then(run) : run()).finally(() => {
      if (this.#sending === sending) this.#sending = undefined;
    });
    this.#sending = sending;
    return sending;
  }

  async #send(ends: (error: unknown) => void, back: boolean): Promise<void> {
    const vault = this.#vault;
    const came = await (await vault)?.send();
    if (this.#vault !== vault) return;
    if (came) {
      this.refused = [...this.refused, ...came.refused];
      await this.#recount(vault);
      for (const error of came.closed) {
        if (anotherAccount(error)) await this.wipe();
        else ends(error);
      }
    }
    if ((came?.sent ?? 0) > 0 || (back && this.copies.size > 0)) this.synced += 1;
  }
}

export interface OfflineOfBackend {
  /** What is kept on this browser for when the connection drops; none for an in-memory backend. */
  readonly offline?: Offline;
}
