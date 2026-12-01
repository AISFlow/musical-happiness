/**
 * What the references of the bodies on screen name (`References.resolve`,
 * batched per turn), kept current by board/wiki change events and refreshed
 * on reconnect or workspace re-entry. One per `Workspace` (`referenceTitles`),
 * scoped by the entered workspace (`${workspaceId}/${id}`); a change heard
 * while a request is in flight always wins over the stale response.
 */
import { SvelteMap } from 'svelte/reactivity';

import { cardsNamed } from '../logic/card-numbers.ts';

import { isBackendError, type Change, type WorkspaceInfo } from './backend.ts';
import type { BoardStore } from './board.svelte.ts';
import {
  linkedBlocksOfChange,
  linkedOfCard,
  recentLinkedCards,
  REFERENCES_AT_ONCE,
  type LinkedBlock,
} from './references.ts';
import type { Paging } from './trash-reads.ts';
import { isOpen } from './workspace-entry.ts';
import type { Workspace } from './workspace.svelte.ts';

/** Where a reference leads. The app hands it in: it has the address bar. */
export interface ReferencePlaces {
  /** The address of what is named; none where the app has no screen for it. */
  href(linked: LinkedBlock): string | undefined;
  /** Shows what is named. */
  open(linked: LinkedBlock): void;
  /** The identifier of the card or the page an address of this workspace names. */
  named(address: string): string | undefined;
}

/** How long a search waits for the next letter before it asks. */
const SEARCH_WAIT_MS = 150;
/** How long what could not be asked waits before it is asked again, the first time. */
const RETRY_FIRST_MS = 5_000;
/** The longest wait between two tries of what could not be asked. */
const RETRY_LONGEST_MS = 60_000;

/** The identifiers asked together in one turn, and the answer they wait for. */
interface Batch {
  workspaceId: string;
  session: number;
  workspaceEpoch: number;
  ids: string[];
  answered: Promise<void>;
}

interface ReadStamp {
  readonly session: number;
  readonly workspaceEpoch: number;
  readonly asked: number;
}

export class ReferenceTitles {
  readonly #workspace: Workspace;
  places = $state.raw<ReferencePlaces>();
  readonly #known = new SvelteMap<string, LinkedBlock | null>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #pending = new Map<string, Promise<void>>();
  #batch: Batch | undefined;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #watched = new Map<string, () => void>();
  #following = false;
  #stopSelf: (() => void) | undefined;
  #session = 0;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #workspaceEpochs = new Map<string, number>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #containerEvictedAt = new Map<string, number>();
  #searches = 0;
  #latest: Promise<LinkedBlock[]> = Promise.resolve([]);
  #entered: string | undefined;
  #ticks = 0;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #changedAt = new Map<string, number>();
  #retryWait = RETRY_FIRST_MS;
  #retry: ReturnType<typeof setTimeout> | undefined;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #unanswered = new Set<string>();

  constructor(workspace: Workspace) {
    this.#workspace = workspace;
    workspace.onClose(() => {
      this.close();
    });
  }

  #epochOf(workspaceId: string): number {
    return this.#workspaceEpochs.get(workspaceId) ?? 0;
  }

  #stamp(
    workspaceId: string,
    session = this.#session,
    workspaceEpoch = this.#epochOf(workspaceId),
  ): ReadStamp {
    return { session, workspaceEpoch, asked: this.#tick() };
  }

  #isValid(workspaceId: string, session: number, workspaceEpoch: number): boolean {
    return session === this.#session && workspaceEpoch === this.#epochOf(workspaceId);
  }

  /** Stops all container/self subscriptions, pending retry timers, and cached titles on close. */
  close(): void {
    this.#stopSelf?.();
    this.#stopSelf = undefined;
    this.#following = false;
    this.#unwatchAll();
    if (this.#retry !== undefined) {
      clearTimeout(this.#retry);
      this.#retry = undefined;
    }
    this.#session += 1;
    this.#ticks += 1;
    this.#searches += 1;
    this.#batch = undefined;
    this.#entered = undefined;
    this.#workspaceEpochs.clear();
    this.#containerEvictedAt.clear();
    this.#pending.clear();
    this.#known.clear();
    this.#changedAt.clear();
    this.#unanswered.clear();
  }

  /** Purges cached reference titles, pending reads, and watches for `workspaceId` on access loss. */
  evictWorkspace(workspaceId: string): void {
    this.#workspaceEpochs.set(workspaceId, this.#epochOf(workspaceId) + 1);
    if (this.#batch?.workspaceId === workspaceId) this.#batch = undefined;
    const prefix = `${workspaceId}/`;
    for (const key of [...this.#pending.keys()]) {
      if (key.startsWith(prefix)) this.#pending.delete(key);
    }
    for (const key of [...this.#known.keys()]) {
      if (key.startsWith(prefix)) this.#known.delete(key);
    }
    for (const key of [...this.#changedAt.keys()]) {
      if (key.startsWith(prefix)) this.#changedAt.delete(key);
    }
    for (const key of [...this.#unanswered]) {
      if (key.startsWith(prefix)) this.#unanswered.delete(key);
    }
    if (this.#entered === workspaceId) this.#unwatchAll();
  }

  /** Purges cached reference titles and watches for `containerId` when it is removed. */
  evictContainer(containerId: string): void {
    this.#watched.get(containerId)?.();
    this.#watched.delete(containerId);
    const tick = this.#tick();
    this.#containerEvictedAt.set(containerId, tick);
    for (const [key, linked] of [...this.#known]) {
      if (linked?.containerId === containerId) {
        this.#changedAt.set(key, tick);
        this.#known.set(key, null);
      }
    }
  }

  /** Prunes cached titles and pending reads for workspaces that are closed or removed. */
  pruneWorkspaces(workspaces: readonly WorkspaceInfo[]): void {
    const isAllowed = (id: string): boolean =>
      id === '' || workspaces.some((one) => isOpen(one) && one.id === id);
    const checkKey = (key: string): void => {
      const slash = key.indexOf('/');
      const wsId = slash >= 0 ? key.slice(0, slash) : '';
      if (!isAllowed(wsId)) this.evictWorkspace(wsId);
    };
    for (const key of [...this.#known.keys()]) checkKey(key);
    for (const key of [...this.#pending.keys()]) checkKey(key);
    for (const key of [...this.#unanswered]) checkKey(key);
    if (this.#entered && !isAllowed(this.#entered)) this.evictWorkspace(this.#entered);
  }

  /** Prunes cached titles and watches in `workspaceId` for containers no longer in `allowed`. */
  pruneContainers(workspaceId: string, allowed: ReadonlySet<string>): void {
    const prefix = `${workspaceId}/`;
    for (const [key, linked] of [...this.#known]) {
      if (key.startsWith(prefix) && linked && !allowed.has(linked.containerId)) {
        this.evictContainer(linked.containerId);
      }
    }
    if (this.#entered === workspaceId) {
      for (const containerId of [...this.#watched.keys()]) {
        if (!allowed.has(containerId)) this.evictContainer(containerId);
      }
    }
  }

  /** Active workspace scope; re-entering a workspace refreshes known titles and drops prior watches. */
  #here(): string {
    const id = this.#workspace.info?.id ?? '';
    if (id === this.#entered) return id;
    const back = this.#entered !== undefined;
    this.#entered = id;
    if (back) {
      // Out of the drawing that noticed: following and unfollowing are no part of it.
      queueMicrotask(() => {
        this.#unwatchAll();
        void this.#ask(this.#knownHere(() => true));
      });
    }
    return id;
  }

  /**
   * What a reference shows: `undefined` while it is being asked (it is asked
   * by this), `null` for what the reader may not see. Read in an effect, it
   * runs again when the answer comes and whenever what it shows changes.
   */
  of(id: string): LinkedBlock | null | undefined {
    const key = `${this.#here()}/${id}`;
    if (!this.#known.has(key)) {
      void this.#ask([id]);
      return undefined;
    }
    const linked = this.#known.get(key);
    // What is drawn follows its board, from out of the drawing that reads it.
    if (linked && !this.#watched.has(linked.containerId)) {
      const { containerId } = linked;
      queueMicrotask(() => {
        this.#watch(containerId);
      });
    }
    return linked;
  }

  /** Whether the reader may see what the identifier names, asked if it is not known. */
  async seen(id: string): Promise<boolean> {
    const key = `${this.#here()}/${id}`;
    if (!this.#known.has(key)) await this.#ask([id]);
    return (this.#known.get(key) ?? null) !== null;
  }

  /** What names the block, a page of it; what is read is known from then on. */
  async to(blockId: string, paging?: Paging): Promise<LinkedBlock[]> {
    const workspaceId = this.#here();
    const stamp = this.#stamp(workspaceId);
    try {
      const found = await this.#workspace.backend.references.to(workspaceId, blockId, paging);
      this.#learn(workspaceId, found, stamp);
      return found;
    } catch (error) {
      this.#failed(error);
      throw error;
    }
  }

  /** Searches referenceable blocks matching `term` (debounced; empty query uses recent board cards). */
  search(term: string, board?: Pick<BoardStore, 'realCards'>): Promise<LinkedBlock[]> {
    this.#searches += 1;
    const mine = this.#searches;
    const workspaceId = this.#here();
    const found = (async (): Promise<LinkedBlock[]> => {
      if (term.trim() === '' && board) {
        const recent = recentLinkedCards(board.realCards);
        this.#learn(workspaceId, recent, this.#stamp(workspaceId));
        return recent;
      }
      await new Promise((resolve) => setTimeout(resolve, SEARCH_WAIT_MS));
      if (mine !== this.#searches) return this.#latest;
      try {
        const stamp = this.#stamp(workspaceId);
        const blocks = await this.#workspace.backend.references.search(workspaceId, term);
        this.#learn(workspaceId, blocks, stamp);
        return mine === this.#searches ? blocks : await this.#latest;
      } catch (error) {
        this.#failed(error);
        return [];
      }
    })();
    this.#latest = found;
    return found;
  }

  /** Cards of `board` (excluding `around`) matching `#` input `typed`. */
  onBoard(typed: string, board: Pick<BoardStore, 'realCards'>, around?: string): LinkedBlock[] {
    const workspaceId = this.#here();
    const others = board.realCards.filter((card) => card.id !== around);
    const found = cardsNamed(others, typed).map(linkedOfCard);
    this.#learn(workspaceId, found, this.#stamp(workspaceId));
    return found;
  }

  #failed(error: unknown): void {
    // A session that is over signs out, whichever workspace is shown by then.
    if (isBackendError(error) && error.status === 401) this.#workspace.report('load', error);
    else if (!isBackendError(error)) console.error(error);
  }

  /** A new moment, after everything heard so far. */
  #tick(): number {
    this.#ticks += 1;
    return this.#ticks;
  }

  #learn(workspaceId: string, blocks: readonly LinkedBlock[], stamp: ReadStamp): void {
    for (const linked of blocks) this.#set(workspaceId, linked.id, linked, stamp);
  }

  /** Holds what was answered for `stamp`, unless evicted or superseded by a newer change. */
  #set(workspaceId: string, id: string, linked: LinkedBlock | null, stamp: ReadStamp): void {
    if (!this.#isValid(workspaceId, stamp.session, stamp.workspaceEpoch)) return;
    const key = `${workspaceId}/${id}`;
    if ((this.#changedAt.get(key) ?? 0) > stamp.asked) return;
    if (linked && (this.#containerEvictedAt.get(linked.containerId) ?? 0) > stamp.asked) {
      this.#known.set(key, null);
      return;
    }
    this.#known.set(key, linked);
  }

  #watch(containerId: string): void {
    if (this.#watched.has(containerId)) return;
    const stop = this.#workspace.backend.watchContainer(containerId, (change) => {
      this.#heard(change);
    });
    this.#watched.set(containerId, stop);
  }

  #unwatchAll(): void {
    for (const stop of this.#watched.values()) stop();
    this.#watched.clear();
  }

  /** Asks for the identifiers that are not being asked, with all that is asked this turn. */
  #ask(ids: readonly string[]): Promise<void> {
    const workspaceId = this.#here();
    this.#follow();
    const waited: Promise<void>[] = [];
    for (const id of ids) {
      const key = `${workspaceId}/${id}`;
      const asked = this.#pending.get(key);
      if (asked) {
        waited.push(asked);
        continue;
      }
      let batch = this.#batch;
      if (
        batch?.workspaceId !== workspaceId ||
        batch.session !== this.#session ||
        batch.workspaceEpoch !== this.#epochOf(workspaceId)
      ) {
        const made: Batch = {
          workspaceId,
          session: this.#session,
          workspaceEpoch: this.#epochOf(workspaceId),
          ids: [],
          answered: Promise.resolve(),
        };
        made.answered = Promise.resolve().then(() => {
          if (this.#batch === made) this.#batch = undefined;
          return this.#read(made);
        });
        this.#batch = batch = made;
      }
      batch.ids.push(id);
      this.#pending.set(key, batch.answered);
      waited.push(batch.answered);
    }
    return Promise.all(waited).then(() => undefined);
  }

  async #read(batch: Batch): Promise<void> {
    const { workspaceId, session, workspaceEpoch, ids, answered } = batch;
    let start = 0;
    try {
      for (; start < ids.length; start += REFERENCES_AT_ONCE) {
        if (!this.#isValid(workspaceId, session, workspaceEpoch)) return;
        const part = ids.slice(start, start + REFERENCES_AT_ONCE);
        const stamp = this.#stamp(workspaceId, session, workspaceEpoch);
        const found = await this.#workspace.backend.references.resolve(workspaceId, part);
        if (!this.#isValid(workspaceId, session, workspaceEpoch)) return;
        for (const id of part) {
          this.#set(workspaceId, id, found.find((linked) => linked.id === id) ?? null, stamp);
        }
      }
      this.#retryWait = RETRY_FIRST_MS;
    } catch (error) {
      if (!this.#isValid(workspaceId, session, workspaceEpoch)) return;
      this.#failed(error);
      const again = !isBackendError(error) || error.status >= 500;
      this.#notAnswered(batch, ids.slice(start), again);
    } finally {
      for (const id of ids) {
        const key = `${workspaceId}/${id}`;
        if (this.#pending.get(key) === answered) this.#pending.delete(key);
      }
    }
  }

  /** Marks unanswered IDs as unseen and schedules exponential-backoff retry for transient errors. */
  #notAnswered(batch: Batch, ids: readonly string[], again: boolean): void {
    const { workspaceId, session, workspaceEpoch } = batch;
    if (!this.#isValid(workspaceId, session, workspaceEpoch)) return;
    const stamp = this.#stamp(workspaceId, session, workspaceEpoch);
    for (const id of ids) {
      const key = `${workspaceId}/${id}`;
      if (!this.#known.has(key)) this.#set(workspaceId, id, null, stamp);
      if (again) this.#unanswered.add(key);
    }
    if (!again || this.#retry !== undefined) return;
    const wait = this.#retryWait;
    this.#retryWait = Math.min(wait * 2, RETRY_LONGEST_MS);
    this.#retry = setTimeout(() => {
      this.#retry = undefined;
      const prefix = `${this.#here()}/`;
      const ids = [...this.#unanswered]
        .filter((key) => key.startsWith(prefix))
        .map((key) => key.slice(prefix.length));
      this.#unanswered.clear();
      void this.#ask(ids);
    }, wait);
  }

  /** The identifiers known in the workspace entered that `wanted` picks. */
  #knownHere(wanted: (linked: LinkedBlock | null) => boolean): string[] {
    const prefix = `${this.#here()}/`;
    return [...this.#known]
      .filter(([key, linked]) => key.startsWith(prefix) && wanted(linked))
      .map(([key]) => key.slice(prefix.length));
  }

  /** Follows what is the reader's own: a connection that is back, a board that came into sight. */
  #follow(): void {
    if (this.#following) return;
    this.#following = true;
    this.#stopSelf = this.#workspace.backend.watchSelf((change) => {
      if (change.kind === 'resync') void this.#ask(this.#knownHere(() => true));
      else if (change.kind === 'container') void this.#ask(this.#knownHere((linked) => !linked));
      // A board the reader is taken off.
      else if (change.kind === 'containerDeleted') this.#heard(change);
    });
  }

  /** A change of a board that something known is on. */
  #heard(change: Change): void {
    const workspaceId = this.#here();
    if (change.kind === 'blocks' || change.kind === 'pages' || change.kind === 'units') {
      const updates = linkedBlocksOfChange(
        change,
        (id) => this.#known.get(`${workspaceId}/${id}`)?.number,
      );
      for (const linked of updates) {
        const key = `${workspaceId}/${linked.id}`;
        if (!this.#held(key)) continue;
        this.#changedAt.set(key, this.#tick());
        this.#known.set(key, linked);
      }
    } else if (change.kind === 'blocksDeleted') {
      for (const id of change.blockIds) this.#unsee(`${workspaceId}/${id}`);
      // A page or chapter goes with those below it, and only it is told of: the rest are asked.
      const { containerId } = change;
      const nested = this.#knownHere(
        (linked) =>
          (linked?.kind === 'page' || linked?.kind === 'unit') &&
          linked.containerId === containerId,
      );
      if (nested.length > 0) void this.#ask(nested);
    } else if (change.kind === 'containerDeleted') {
      for (const id of this.#knownHere((linked) => linked?.containerId === change.containerId)) {
        this.#unsee(`${workspaceId}/${id}`);
      }
    }
  }

  /** Whether the entry is known or being asked: a change of it is newer than an answer on the way. */
  #held(key: string): boolean {
    return this.#known.has(key) || this.#pending.has(key);
  }

  #unsee(key: string): void {
    if (!this.#held(key) || this.#known.get(key) === null) return;
    this.#changedAt.set(key, this.#tick());
    this.#known.set(key, null);
  }
}

const titles = new WeakMap<Workspace, ReferenceTitles>();

/** Existing reference-title cache for `workspace`, without allocating one if unused. */
export function peekReferenceTitles(workspace: Workspace): ReferenceTitles | undefined {
  return titles.get(workspace);
}

/** What the references shown in a workspace name: one for all its screens. */
export function referenceTitles(workspace: Workspace): ReferenceTitles {
  const held = titles.get(workspace);
  if (held) return held;
  const made = new ReferenceTitles(workspace);
  titles.set(workspace, made);
  return made;
}
