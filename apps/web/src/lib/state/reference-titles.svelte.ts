/**
 * What the references of the bodies on screen name (`References.resolve`,
 * batched per turn), kept current by board/wiki change events and refreshed
 * on reconnect or workspace re-entry. One per `Workspace` (`referenceTitles`),
 * scoped by the entered workspace (`${workspaceId}/${id}`); a change heard
 * while a request is in flight always wins over the stale response.
 */
import { cardsNamed } from '../logic/card-numbers.ts';

import { isBackendError, type Change, type WorkspaceInfo } from './backend.ts';
import type { BoardStore } from './board.svelte.ts';
import { KnownReferences } from './known-references.ts';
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
  /** Shows the library of the workspace, which opens the paper left for it (paper-jump). */
  openLibrary?(workspaceId: string): void;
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

const plainSet = <T>(values?: Iterable<T>): Set<T> => new Set(values);
const plainMap = <K, V>(): Map<K, V> => new Map();

export class ReferenceTitles {
  readonly #workspace: Workspace;
  places = $state.raw<ReferencePlaces>();
  readonly #known = new KnownReferences();
  readonly #watched = plainMap<string, () => void>();
  readonly #allowedContainers = plainMap<string, Set<string>>();
  #syncedContainers: readonly unknown[] | undefined;
  #batch: Batch | undefined;
  #following = false;
  #stopSelf: (() => void) | undefined;
  #searches = 0;
  #latest: Promise<LinkedBlock[]> = Promise.resolve([]);
  #entered: string | undefined;
  #retryWait = RETRY_FIRST_MS;
  #retry: ReturnType<typeof setTimeout> | undefined;

  constructor(workspace: Workspace) {
    this.#workspace = workspace;
    this.#syncAllowedHere(workspace.info?.id ?? '');
    workspace.onClose(() => {
      this.close();
    });
  }

  #syncAllowedHere(workspaceId: string): void {
    const { containers, entered, info } = this.#workspace;
    if (!workspaceId || entered !== 'ready' || info?.id !== workspaceId) return;
    if (this.#syncedContainers === containers && this.#allowedContainers.has(workspaceId)) return;
    this.#syncedContainers = containers;
    const known = this.#allowedContainers.get(workspaceId) ?? plainSet<string>();
    this.#allowedContainers.set(workspaceId, known);
    for (const one of containers) known.add(one.id);
  }

  /** Stops all container/self subscriptions, pending retry timers, and cached titles on close. */
  close(): void {
    this.#stopSelf?.();
    [this.#stopSelf, this.#following, this.#syncedContainers] = [undefined, false, undefined];
    this.#unwatchAll();
    clearTimeout(this.#retry);
    [this.#retry, this.#batch, this.#entered] = [undefined, undefined, undefined];
    this.#searches += 1;
    this.#latest = Promise.resolve([]);
    this.#allowedContainers.clear();
    this.#known.clear();
  }

  /** Purges cached reference titles, pending reads, and watches for `workspaceId` on access loss. */
  evictWorkspace(workspaceId: string): void {
    this.#allowedContainers.delete(workspaceId);
    if (this.#batch?.workspaceId === workspaceId) this.#batch = undefined;
    this.#known.leave(workspaceId);
    if (this.#entered === workspaceId) {
      this.#syncedContainers = undefined;
      this.#unwatchAll();
    }
  }

  /** Purges cached reference titles and watches for `containerId` when it is removed. */
  evictContainer(containerId: string): void {
    this.#watched.get(containerId)?.();
    this.#watched.delete(containerId);
    for (const set of this.#allowedContainers.values()) set.delete(containerId);
    this.#known.loseContainer(containerId);
  }

  /** Prunes cached titles and pending reads for workspaces that are closed or removed. */
  pruneWorkspaces(workspaces: readonly WorkspaceInfo[]): void {
    const allowed = plainSet(workspaces.filter(isOpen).map((one) => one.id));
    const dropped = plainSet<string>();
    const check = (wsId: string | undefined): void => {
      if (wsId && !allowed.has(wsId)) dropped.add(wsId);
    };
    for (const wsId of [...this.#known.workspaces(), ...this.#allowedContainers.keys()])
      check(wsId);
    check(this.#entered);
    for (const wsId of dropped) this.evictWorkspace(wsId);
  }

  /**
   * Evicts containers in `previous − allowed` when the sidebar refreshes:
   * diffing against the last sidebar set preserves open template boards and
   * courses (which `workspace.containers` omits) across `resync` while still
   * tearing down containers removed from the sidebar.
   */
  pruneContainers(workspaceId: string, allowed: ReadonlySet<string>): void {
    const previous = this.#allowedContainers.get(workspaceId);
    this.#allowedContainers.set(workspaceId, plainSet(allowed));
    if (this.#workspace.info?.id === workspaceId)
      this.#syncedContainers = this.#workspace.containers;
    if (!previous) return;
    for (const id of [...previous]) if (!allowed.has(id)) this.evictContainer(id);
  }

  /** Active workspace scope; re-entering a workspace refreshes known titles and drops prior watches. */
  #here(): string {
    const id = this.#workspace.info?.id ?? '';
    if (id !== this.#entered) this.#syncedContainers = undefined;
    this.#syncAllowedHere(id);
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

  /** Whether the last resolution of `id` failed transiently and awaits retry. */
  isUnanswered(id: string): boolean {
    return this.#known.unanswered.has(`${this.#here()}/${id}`);
  }

  /** Whether the reader may see what the identifier names, asked if it is not known. */
  async seen(id: string): Promise<boolean> {
    const key = `${this.#here()}/${id}`;
    if (!this.#known.has(key) || this.#known.unanswered.has(key) || this.#known.pending.has(key))
      await this.#ask([id]);
    return (this.#known.get(key) ?? null) !== null;
  }

  /** What names the block, a page of it; what is read is known from then on. */
  async to(blockId: string, paging?: Paging): Promise<LinkedBlock[]> {
    const workspaceId = this.#here();
    const stamp = this.#known.stamp(workspaceId);
    try {
      const found = await this.#workspace.backend.references.to(workspaceId, blockId, paging);
      this.#known.learn(workspaceId, found, stamp);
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
        this.#known.learn(workspaceId, recent, this.#known.stamp(workspaceId));
        return recent;
      }
      await new Promise((resolve) => setTimeout(resolve, SEARCH_WAIT_MS));
      if (mine !== this.#searches) return this.#latest;
      try {
        const stamp = this.#known.stamp(workspaceId);
        const blocks = await this.#workspace.backend.references.search(workspaceId, term);
        this.#known.learn(workspaceId, blocks, stamp);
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
    this.#known.learn(workspaceId, found, this.#known.stamp(workspaceId));
    return found;
  }

  #failed(error: unknown): void {
    // A session that is over signs out, whichever workspace is shown by then.
    if (isBackendError(error) && error.status === 401) this.#workspace.report('load', error);
    else if (!isBackendError(error)) console.error(error);
  }

  #watch(containerId: string): void {
    if (this.#watched.has(containerId)) return;
    this.#watched.set(
      containerId,
      this.#workspace.backend.watchContainer(containerId, (change) => {
        this.#heard(change);
      }),
    );
  }

  #unwatchAll(): void {
    for (const stop of this.#watched.values()) stop();
    this.#watched.clear();
  }

  /** Asks for the identifiers that are not being asked, with all that is asked this turn. */
  #ask(ids: readonly string[]): Promise<void> {
    const wsId = this.#here();
    const [s, epoch] = [this.#known.session, this.#known.epochOf(wsId)];
    this.#follow();
    const waited: Promise<void>[] = [];
    for (const id of ids) {
      const key = `${wsId}/${id}`;
      const asked = this.#known.pending.get(key);
      if (asked) {
        waited.push(asked);
        continue;
      }
      let batch = this.#batch;
      if (batch?.workspaceId !== wsId || batch.session !== s || batch.workspaceEpoch !== epoch) {
        this.#known.enter(wsId);
        const made: Batch = {
          workspaceId: wsId,
          session: s,
          workspaceEpoch: epoch,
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
      this.#known.pending.set(key, batch.answered);
      waited.push(batch.answered);
    }
    return Promise.all(waited).then(() => undefined);
  }

  async #read(batch: Batch): Promise<void> {
    const { workspaceId, session, workspaceEpoch, ids, answered } = batch;
    let start = 0;
    try {
      for (; start < ids.length; start += REFERENCES_AT_ONCE) {
        if (!this.#known.isValid(workspaceId, session, workspaceEpoch)) return;
        const part = ids.slice(start, start + REFERENCES_AT_ONCE);
        const stamp = this.#known.stamp(workspaceId, session, workspaceEpoch);
        const found = await this.#workspace.backend.references.resolve(workspaceId, part);
        if (!this.#known.isValid(workspaceId, session, workspaceEpoch)) return;
        for (const id of part) {
          this.#known.answer(
            workspaceId,
            id,
            found.find((linked) => linked.id === id) ?? null,
            stamp,
          );
        }
      }
      this.#retryWait = RETRY_FIRST_MS;
    } catch (error) {
      if (!this.#known.isValid(workspaceId, session, workspaceEpoch)) return;
      this.#failed(error);
      const again = !isBackendError(error) || error.status >= 500;
      this.#notAnswered(batch, ids.slice(start), again);
    } finally {
      for (const id of ids) {
        const key = `${workspaceId}/${id}`;
        if (this.#known.pending.get(key) === answered) this.#known.pending.delete(key);
      }
    }
  }

  /** Marks unanswered IDs as unseen and schedules exponential-backoff retry for transient errors. */
  #notAnswered(batch: Batch, ids: readonly string[], again: boolean): void {
    const { workspaceId, session, workspaceEpoch } = batch;
    if (!this.#known.isValid(workspaceId, session, workspaceEpoch)) return;
    const stamp = this.#known.stamp(workspaceId, session, workspaceEpoch);
    for (const id of ids) {
      const key = `${workspaceId}/${id}`;
      if (!this.#known.has(key)) this.#known.answer(workspaceId, id, null, stamp);
      if (again) this.#known.unanswered.add(key);
      else this.#known.unanswered.delete(key);
    }
    if (!again || this.#retry !== undefined) return;
    const wait = this.#retryWait;
    this.#retryWait = Math.min(wait * 2, RETRY_LONGEST_MS);
    this.#retry = setTimeout(() => {
      this.#retry = undefined;
      const prefix = `${this.#here()}/`;
      const retryIds: string[] = [];
      for (const key of [...this.#known.unanswered]) {
        if (key.startsWith(prefix)) retryIds.push(key.slice(prefix.length));
        else this.#known.unanswered.delete(key);
      }
      if (retryIds.length > 0) void this.#ask(retryIds);
    }, wait);
  }

  /** The identifiers known in the workspace entered that `wanted` picks. */
  #knownHere(wanted: (linked: LinkedBlock | null) => boolean): string[] {
    return this.#known.idsIn(this.#here(), wanted);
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
    const wsId = this.#here();
    if (change.kind === 'blocks' || change.kind === 'pages' || change.kind === 'units') {
      const numOf = (id: string): number | undefined => this.#known.get(`${wsId}/${id}`)?.number;
      for (const linked of linkedBlocksOfChange(change, numOf)) {
        this.#known.hear(`${wsId}/${linked.id}`, linked);
      }
    } else if (change.kind === 'journalEntries') {
      const ids = change.entryIds.filter((id) => this.#known.held(`${wsId}/${id}`));
      if (ids.length > 0) void this.#ask(ids);
    } else if (change.kind === 'blocksDeleted') {
      for (const id of change.blockIds) this.#known.unsee(`${wsId}/${id}`);
      const nested = this.#knownHere(
        (l) => (l?.kind === 'page' || l?.kind === 'unit') && l.containerId === change.containerId,
      );
      if (nested.length > 0) void this.#ask(nested);
    } else if (change.kind === 'containerDeleted') {
      for (const id of this.#knownHere((l) => l?.containerId === change.containerId)) {
        this.#known.unsee(`${wsId}/${id}`);
      }
    }
  }
}

const titles = new WeakMap<Workspace, ReferenceTitles>();
export const peekReferenceTitles = (workspace: Workspace): ReferenceTitles | undefined =>
  titles.get(workspace);
export function referenceTitles(workspace: Workspace): ReferenceTitles {
  const held = titles.get(workspace) ?? new ReferenceTitles(workspace);
  titles.set(workspace, held);
  return held;
}
