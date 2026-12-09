/**
 * What a transclusion shows, read for the reader (transclusion-read.ts draws
 * its place, the app's TransclusionBlock.svelte what is in it): the card, the
 * page or the unit it names, as `References.resolve` lets the reader see it,
 * and its body, read as the card's, the page's or the unit's own screen reads
 * it. What the reader may not see is never read: what resolves to nothing (a
 * block not there, in the trash, of a container the reader does not read, or
 * a diary's entry, which `References` never names) is `unseen`, and so is what
 * the server answers 404 or 403 for; a read that failed otherwise is
 * `failed`, to be tried again.
 *
 * While it is held, a change of what it shows that its container tells of
 * (its title, its body written by its room) reads it again; one deleted is
 * read again too, and is then unseen. `stop` ends all of it: an answer that
 * comes after is dropped.
 */
import type { DocNode } from '../editor/schema.ts';

import { isBackendError, type Change } from './backend.ts';
import { referenceTitles } from './reference-titles.svelte.ts';
import type { LinkedBlock } from './references.ts';
import { mentionedIn } from './user-names.ts';
import type { Workspace } from './workspace.svelte.ts';

/** What a transclusion shows, as far as it is read. */
export type TranscludedState =
  | { readonly status: 'loading' }
  | { readonly status: 'unseen' }
  | { readonly status: 'failed' }
  | { readonly status: 'shown'; readonly block: LinkedBlock; readonly body: DocNode | null };

/** How long the changes of what is shown are gathered before it is read again. */
const READ_AGAIN_AFTER_MS = 400;

/** Whether a `LinkedBlock.kind` may be transcluded or previewed whole (never Diary `'entry'` or `'view'`). */
export function isTranscludedKind(kind: string): boolean {
  return kind === 'card' || kind === 'page' || kind === 'unit' || kind === 'journal_entry';
}

/** The body of what is named, read as its own screen reads it. */
async function bodyOf(workspace: Workspace, block: LinkedBlock): Promise<DocNode | null> {
  const { backend } = workspace;
  switch (block.kind) {
    case 'card':
      return (await backend.card(block.containerId, block.id)).body;
    case 'page': {
      if (!backend.wiki) throw new Error('this backend has no wikis');
      return (await backend.wiki.page(block.containerId, block.id)).body;
    }
    case 'unit': {
      if (!backend.course) throw new Error('this backend has no courses');
      return (await backend.course.unit(block.containerId, block.id)).body;
    }
    case 'journal_entry': {
      if (!backend.journals) throw new Error('this backend has no journals');
      const api = await backend.journals();
      return (await api.getEntry(block.containerId, block.id)).body;
    }
    default:
      throw new Error(`a ${block.kind} is not shown whole`);
  }
}

/** Whether a change of a container tells of the block `id`. */
export function changeTells(change: Change, id: string): boolean {
  switch (change.kind) {
    case 'blocks':
      return change.blocks.some((block) => block.id === id);
    case 'pages':
      return change.pages.some((page) => page.id === id);
    case 'units':
      return change.units.some((unit) => unit.id === id);
    case 'journalEntries':
      return change.entryIds.includes(id);
    case 'blocksDeleted':
      return change.blockIds.includes(id);
    case 'containerDeleted':
    case 'resync':
      return true;
    default:
      return false;
  }
}

export class Transcluded {
  /** What is known now of what is shown. */
  state = $state.raw<TranscludedState>({ status: 'loading' });

  readonly id: string;
  readonly #workspace: Workspace;
  #reading = 0;
  #stopped = false;
  #watching: { containerId: string; stop: () => void } | undefined;
  #again: ReturnType<typeof setTimeout> | undefined;

  constructor(workspace: Workspace, id: string) {
    this.#workspace = workspace;
    this.id = id;
  }

  /** Immediately marks this transclusion unseen (revoked or deleted) and stops watching. */
  unsee(): void {
    this.#reading += 1;
    this.#stopWatch();
    this.state = { status: 'unseen' };
  }

  /** Reads what is shown (again); an answer to a reading before this one is dropped. */
  async read(): Promise<void> {
    if (this.#stopped) return;
    const reading = ++this.#reading;
    const current = (): boolean => !this.#stopped && reading === this.#reading;
    try {
      const titles = referenceTitles(this.#workspace);
      const seen = await titles.seen(this.id);
      const block = titles.of(this.id);
      if (!current()) return;
      if (!seen || !block || !isTranscludedKind(block.kind)) {
        this.#stopWatch();
        this.state = { status: !seen && titles.isUnanswered(this.id) ? 'failed' : 'unseen' };
        return;
      }
      const body = await bodyOf(this.#workspace, block);
      if (!current()) return;
      void this.#workspace.learnUsers(mentionedIn(body));
      this.state = { status: 'shown', block, body };
      this.#watch(block.containerId);
    } catch (error) {
      if (!current()) return;
      const refused = isBackendError(error) && (error.status === 404 || error.status === 403);
      if (refused) this.#stopWatch();
      this.state = { status: refused ? 'unseen' : 'failed' };
    }
  }

  /** Reads again what a change of the container tells of, once its changes pause. */
  #watch(containerId: string): void {
    if (this.#watching?.containerId === containerId) return;
    this.#watching?.stop();
    const stop = this.#workspace.backend.watchContainer(containerId, (change) => {
      if (change.kind === 'containerDeleted') {
        this.unsee();
        return;
      }
      if (!changeTells(change, this.id)) return;
      clearTimeout(this.#again);
      this.#again = setTimeout(() => void this.read(), READ_AGAIN_AFTER_MS);
    });
    this.#watching = { containerId, stop };
  }

  #stopWatch(): void {
    clearTimeout(this.#again);
    this.#again = undefined;
    this.#watching?.stop();
    this.#watching = undefined;
  }

  /** Stops reading and following what is shown. */
  stop(): void {
    this.#stopped = true;
    this.#stopWatch();
  }
}

interface SharedEntry {
  readonly read: Transcluded;
  refs: number;
  inFlight: Promise<void> | undefined;
}

/** A ref-counted lease on a shared `Transcluded` reader, deduplicating fetches and watches. */
export interface TranscludedLease {
  readonly read: Transcluded;
  /** Starts or joins the current fetch unless already shown. */
  ensure(): Promise<void>;
  /** Forces a fresh read (or joins one already in flight). */
  retry(): Promise<void>;
  /** Releases this lease; stops watching when the last lease on this target ends. */
  release(): void;
}

const plainMap = <K, V>(): Map<K, V> => new Map();
const sharedByWorkspace = new WeakMap<Workspace, Map<string, SharedEntry>>();

function sharedMapOf(workspace: Workspace): Map<string, SharedEntry> {
  let held = sharedByWorkspace.get(workspace);
  if (!held) {
    const created = plainMap<string, SharedEntry>();
    held = created;
    sharedByWorkspace.set(workspace, created);
    workspace.onClose(() => {
      for (const entry of created.values()) entry.read.stop();
      created.clear();
    });
  }
  return held;
}

/** Acquires a shared, ref-counted `Transcluded` reader keyed by `(workspace, workspaceId, id)`. */
export function acquireTranscluded(workspace: Workspace, id: string): TranscludedLease {
  const map = sharedMapOf(workspace);
  const key = `${workspace.info?.id ?? ''}/${id}`;
  let entry = map.get(key);
  if (!entry) {
    entry = { read: new Transcluded(workspace, id), refs: 0, inFlight: undefined };
    map.set(key, entry);
  }
  entry.refs += 1;
  const active = entry;
  let released = false;
  const run = (): Promise<void> => {
    if (active.inFlight) return active.inFlight;
    const promise = active.read.read().finally(() => {
      if (active.inFlight === promise) active.inFlight = undefined;
    });
    active.inFlight = promise;
    return promise;
  };
  return {
    read: active.read,
    ensure: () => (active.read.state.status === 'shown' ? Promise.resolve() : run()),
    retry: () => run(),
    release: () => {
      if (released) return;
      released = true;
      active.refs -= 1;
      if (active.refs <= 0) {
        if (map.get(key) === active) map.delete(key);
        active.read.stop();
      }
    },
  };
}
