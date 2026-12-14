/**
 * Everything the reader watches go between the page and the server, in one
 * stack at the bottom right of the page (features/shell/Transfers.svelte):
 * the archives exported and imported (`Workspace.exportContainer`,
 * `exportWorkspace`, `importArchive`), and every file uploaded (`upload`: an
 * attachment of a card, an image or a file block of a body, a new version of
 * a file).
 *
 * Each shows its progress, and stays a moment after it is done; that moment
 * waits while the reader points at the stack or is in it (`holdWhile`). A failed
 * upload stays, with why, until it is dismissed, and one that can be sent
 * again says so (`retry`); a failed archive is told where problems are. One
 * dismissed while under way is given up and told nothing, unless what it did
 * by then could not be taken back (`UploadKept`): it comes back to say so. An
 * import the server holds (`finishing`) is not given up: nothing stops it there,
 * so it stays until the server answers how it ended; with that answer lost, it
 * stays (`unanswered`), and the same is not imported again until it is dismissed.
 * Each belongs to the workspace it was started in and is shown only there; it
 * goes on meanwhile.
 *
 * Only a start, an end and a failure are said (`said`), each in its turn, so
 * that two at once are both heard: not the counts that change with every part.
 */
import { isBackendError } from './backend.ts';
import type { ProblemAction } from './workspace.svelte.ts';

/** Why an upload failed, for the words that say it (`failureOf`). */
export type UploadFailure =
  /** Larger than the server takes (413; `limit` says how large it may be). */
  | 'too-large'
  /** The server takes no file of this name (400 naming the `Upload-Metadata` header). */
  | 'refused'
  /** No answer: the connection dropped. */
  | 'network'
  /** No longer the reader's to add to (403), or no longer there (404). */
  | 'forbidden'
  /** The reader has as many uploads open as one may (429 `too_many_uploads`). */
  | 'busy'
  /** Not now: the server had no room for it (429, but for the reader's own uploads). */
  | 'room'
  /** The organization's logical storage quota is full (507 `storage_full`). */
  | 'storage-full'
  /** More than the organization's plan stores: of one file, or of them all (403 `plan_limit`). */
  | 'plan'
  /** What it was going up for closed before it was in (a body's image or file). */
  | 'left'
  /** Given up once it was in already (attached), and not taken out again: it stays there. */
  | 'kept'
  | 'failed';

/** Something on its way down or up, for the reader to watch. */
export interface Transfer {
  readonly id: number;
  readonly kind: 'export' | 'import' | 'upload';
  /** What is moved: the board's title, the workspace's, or the file's name. */
  readonly name: string;
  readonly done: number;
  /** 0 while the length is not known. */
  readonly total: number;
  readonly finished: boolean;
  /** Why an upload failed: it stays until dismissed. */
  readonly failure?: UploadFailure;
  /** With `too-large`, the largest file the server takes, when it said. */
  readonly limit?: number;
  /** Sends a failed upload again, where that can be done. */
  readonly retry?: () => void;
  /** The workspace it was started in: it is shown there only. */
  readonly workspaceId?: string;
  /** The card a file is attached to: its list of attachments shows it in place. */
  readonly card?: string;
  /**
   * The server may hold it (an import asked for): giving up the wait would not stop
   * it, so it is not given up, and goes on until the server answers.
   */
  readonly finishing?: boolean;
  /** Its answer was lost once the server held it: it may still be going on there. */
  readonly unanswered?: boolean;
  /** What it did, kept for the reader who left what started it (`RunWatch.told`). */
  readonly note?: string;
}

/** One start, end or failure, as it was when it was said; `key` tells each from the others. */
export interface Saying {
  readonly key: number;
  readonly transfer: Transfer;
}

/**
 * What an upload's `send` throws when it was given up only once it had done
 * its work (a file attached), and that could not be undone: the upload comes
 * back to say it stays where it went.
 */
export class UploadKept extends Error {
  constructor(cause: unknown) {
    super('given up once it was in, and not taken out again', { cause });
    this.name = 'UploadKept';
  }
}

/** What a transfer is given to report how far it is, and to be given up by. */
export interface TransferOptions {
  onProgress: (progress: { sentBytes: number; totalBytes: number }) => void;
  /** Whether the server may hold it now (`ImportUploadOptions.onHeld`): it is `finishing`. */
  onHeld: (held: boolean) => void;
  signal: AbortSignal;
}

/** What the one who starts an export or import follows it by (`Transfers.run`). */
export interface RunWatch<T> {
  /**
   * Gives it up as the shell's Stop does (a dialog the reader closed). Once the server
   * holds it, the reader left it to its card: it goes on, and is not given up after.
   */
  readonly signal?: AbortSignal;
  /**
   * Told its transfer's id in `list` as it begins; asked again for what is moved already
   * (`key`), the id of that one, and nothing more is done.
   */
  readonly begun?: (id: number) => void;
  /** What it did, in words, for its card to keep when the reader left it so. */
  readonly told?: (result: T) => string;
}

/**
 * Whether an import the server held ended with its answer lost: none came (the
 * connection), or a gateway's in its place (no problem of the server's own).
 */
const unanswered = (error: unknown): boolean =>
  isBackendError(error) &&
  (error.status === 0 || (error.status >= 500 && error.type === 'about:blank'));

/** A file to upload (`Transfers.upload`). */
export interface UploadRequest<T> {
  readonly file: File;
  readonly card?: string;
  /** Uploads it, and does whatever comes of it (attaches it): all of it again on `retry`. */
  readonly send: (options: TransferOptions) => Promise<T>;
  /**
   * Whether a failure can be sent again: not where its place is gone with it (a
   * body's). Even so, only one that sending again may get past is offered it.
   */
  readonly retryable?: boolean;
}

/** What the stack is of (the `Workspace`): what it tells there, and the workspace shown. */
export interface TransferShell {
  /** A failed archive, as a problem of its kind. */
  report(kind: ProblemAction, error: unknown): void;
  /** Whether a failed upload's error ended the session or closed the workspace (done then). */
  ends(error: unknown): boolean;
  /** The workspace shown: what starts now is of it. */
  readonly info: { readonly id: string } | undefined;
}

/**
 * The failures that sending the same file again may get past: the connection,
 * the uploads open, something the server did not say. Not a file too large, a
 * name refused, or a card that is no longer the reader's.
 */
const PASSING: readonly UploadFailure[] = ['network', 'busy', 'room', 'failed'];

/** How long a finished transfer stays in sight, in milliseconds. */
export const TRANSFER_STAYS = 6_000;

/**
 * How many of the latest sayings are kept for the stack to read. More said at
 * once, as many files dropped together start, are not all read: the last are.
 */
const SAYINGS_KEPT = 20;

/** Why an upload failed, from what it failed with. */
export function failureOf(error: unknown): { failure: UploadFailure; limit?: number } {
  if (!isBackendError(error)) return { failure: 'failed' };
  switch (error.status) {
    case 0:
      return { failure: 'network' };
    case 400:
      // Only the name is the reader's to change: a refusal of anything else, a stalled
      // part, say, is a failure on the way.
      return {
        failure: error.errors.some((one) => one.header === 'Upload-Metadata')
          ? 'refused'
          : 'failed',
      };
    case 403:
      return { failure: error.reason === 'plan_limit' ? 'plan' : 'forbidden' };
    case 404:
      return { failure: 'forbidden' };
    case 413:
      return error.reason === 'storage_full'
        ? { failure: 'storage-full' }
        : error.limit
          ? { failure: 'too-large', limit: error.limit }
          : { failure: 'too-large' };
    case 429:
      return { failure: error.reason === 'too_many_uploads' ? 'busy' : 'room' };
    case 507:
      return { failure: 'storage-full' };
    default:
      return { failure: 'failed' };
  }
}

export class Transfers {
  list = $state.raw<Transfer[]>([]);
  /** The latest starts, ends and failures, oldest first, as each was then: what a screen reader is told. */
  said = $state.raw<readonly Saying[]>([]);
  readonly #shell: TransferShell;
  #count = 0;
  #sayings = 0;
  /** What gives up each transfer under way. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #running = new Map<number, { stop: AbortController; workspaceId: string | undefined }>();
  /** Upload IDs invalidated by session/workspace cleanup (`UploadKept` must not resurrect them). */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #purged = new Set<number>();
  /** What each export or import moves: the same is not moved twice at once. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #keys = new Map<number, string>();
  /** The timers of those finished, until they go. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #going = new Map<number, ReturnType<typeof setTimeout>>();
  /** Whether the stack is held as it is (`holdWhile`): asked when a finished one would go. */
  #held: () => boolean = () => false;

  /** `shell` is asked when a transfer starts, and when one fails. */
  constructor(shell: TransferShell) {
    this.#shell = shell;
  }
  /** Those of the workspace `workspaceId` (and those of none), oldest first. */
  of(workspaceId: string | undefined): Transfer[] {
    return this.list.filter(
      (one) => one.workspaceId === undefined || one.workspaceId === workspaceId,
    );
  }

  /**
   * Runs an export or an import that the reader can watch. A failed one is
   * told as a problem, and goes; one given up is told nothing. The same thing
   * (`key`) is not moved twice at once: asked again meanwhile, nothing more is done,
   * nor while the card of one whose answer was lost stays.
   */
  async run<T>(
    kind: 'export' | 'import',
    key: string,
    name: string,
    run: (options: TransferOptions) => Promise<T>,
    { signal, begun, told }: RunWatch<T> = {},
  ): Promise<T | undefined> {
    if (signal?.aborted) return undefined;
    const moving = [...this.#keys].find(([, held]) => held === key);
    if (moving) {
      begun?.(moving[0]);
      return undefined;
    }
    const id = this.#begin({ kind, name, total: 0 });
    this.#keys.set(id, key);
    begun?.(id);
    let left = false;
    const giveUp = () => {
      if (this.list.some((one) => one.id === id && one.finishing)) left = true;
      else this.dismiss(id);
    };
    signal?.addEventListener('abort', giveUp, { once: true });
    try {
      return await this.#send(id, run, {
        failed: (error) => {
          if (this.list.some((one) => one.id === id && one.finishing) && unanswered(error)) {
            this.#change(id, { finishing: undefined, unanswered: true });
            this.#say(id);
            return;
          }
          this.#remove(id);
          this.#shell.report(kind, error);
        },
        told: (result) => (left ? told?.(result) : undefined),
      });
    } finally {
      signal?.removeEventListener('abort', giveUp);
      if (!this.list.some((one) => one.id === id && one.unanswered)) this.#keys.delete(id);
    }
  }

  /**
   * Uploads a file that the reader can watch: what `send` gives, or undefined
   * when it failed (it stays, with why) or was given up. Its `id` is at once
   * the transfer's.
   */
  upload<T>(request: UploadRequest<T>): { id: number; done: Promise<T | undefined> } {
    const { file, card } = request;
    const id = this.#begin({
      kind: 'upload',
      name: file.name.normalize('NFC'),
      total: file.size,
      card,
    });
    return { id, done: this.#sendFile(id, request) };
  }

  /**
   * An upload under way is given up because what it was going up for closed:
   * it stays, failed for that reason, until dismissed.
   */
  leave(id: number): void {
    const running = this.#running.get(id);
    if (!running) return;
    this.#change(id, { failure: 'left' });
    running.stop.abort();
    this.#say(id);
  }

  /**
   * Takes a transfer out of sight; one under way is given up. One the server holds
   * (`finishing`) stays: giving up the wait would not stop it.
   */
  dismiss(id: number): void {
    if (this.list.some((one) => one.id === id && one.finishing)) return;
    this.#remove(id);
  }

  #remove(id: number): void {
    if (this.list.some((one) => one.id === id && one.unanswered)) this.#keys.delete(id);
    this.#running.get(id)?.stop.abort();
    clearTimeout(this.#going.get(id));
    this.#going.delete(id);
    this.list = this.list.filter((one) => one.id !== id);
  }

  /** Aborts and removes all transfers belonging to `workspaceId` (on workspace lock or eviction). */
  dismissWorkspace(workspaceId: string): void {
    for (const [id, running] of this.#running) {
      if (running.workspaceId === workspaceId) {
        this.#purged.add(id);
        running.stop.abort();
      }
    }
    for (const one of this.list) {
      if (one.workspaceId === workspaceId) {
        clearTimeout(this.#going.get(one.id));
        this.#going.delete(one.id);
        if (one.unanswered) this.#keys.delete(one.id);
      }
    }
    this.list = this.list.filter((one) => one.workspaceId !== workspaceId);
    this.said = this.said.filter((one) => one.transfer.workspaceId !== workspaceId);
  }

  /** Aborts and purges listed and in-flight transfers whose workspace is not in `allowed`. */
  pruneWorkspaces(allowed: ReadonlySet<string>): void {
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- transient deduplication set
    const dropped = new Set<string>();
    for (const one of this.list) {
      if (one.workspaceId && !allowed.has(one.workspaceId)) dropped.add(one.workspaceId);
    }
    for (const running of this.#running.values()) {
      if (running.workspaceId && !allowed.has(running.workspaceId)) {
        dropped.add(running.workspaceId);
      }
    }
    for (const workspaceId of dropped) this.dismissWorkspace(workspaceId);
  }

  /** Aborts all running transfers, clears retention timers, and resets state on session close. */
  clear(): void {
    for (const [id, running] of this.#running) {
      this.#purged.add(id);
      running.stop.abort();
    }
    this.#running.clear();
    for (const timer of this.#going.values()) clearTimeout(timer);
    this.#going.clear();
    this.#keys.clear();
    this.list = [];
    this.said = [];
  }

  /**
   * The finished stay while `held` says the stack is held (the pointer over it,
   * the focus in it): asked when one would go, it then stays another moment.
   * What it gives stops the asking.
   */
  holdWhile(held: () => boolean): () => void {
    this.#held = held;
    return () => {
      if (this.#held === held) this.#held = () => false;
    };
  }

  /** The stack was let go of: the finished stay their whole moment from now, but what keeps a note. */
  restart(): void {
    for (const one of this.list) if (one.finished && !one.note) this.#goLater(one.id);
  }

  #begin(fields: Omit<Transfer, 'id' | 'done' | 'finished' | 'workspaceId'>): number {
    this.#count += 1;
    const id = this.#count;
    const workspaceId = this.#shell.info?.id;
    this.list = [...this.list, { id, done: 0, finished: false, workspaceId, ...fields }];
    this.#say(id);
    return id;
  }

  async #sendFile<T>(id: number, request: UploadRequest<T>): Promise<T | undefined> {
    const failed = (error: unknown): void => {
      // A session that ended, or a workspace that closed, is told by the shell itself.
      this.#shell.ends(error);
      if (error !== undefined && !isBackendError(error)) console.error(error);
      const again = (): void => {
        this.#change(id, { failure: undefined, limit: undefined, retry: undefined, done: 0 });
        this.#say(id);
        void this.#sendFile(id, request);
      };
      const why = failureOf(error);
      const passing = request.retryable && PASSING.includes(why.failure);
      this.#change(id, { ...why, retry: passing ? again : undefined });
      this.#say(id);
    };
    return this.#send(id, request.send, { failed });
  }

  /**
   * Runs one transfer: its progress, its end; `failed` is told how it failed, unless
   * given up, and `told` gives the words its card keeps of what it did, if any: it
   * stays then until dismissed.
   */
  async #send<T>(
    id: number,
    run: (options: TransferOptions) => Promise<T>,
    {
      failed,
      told,
    }: { failed: (error: unknown) => void; told?: (result: T) => string | undefined },
  ): Promise<T | undefined> {
    const stop = new AbortController();
    const begun = this.list.find((one) => one.id === id);
    this.#running.set(id, { stop, workspaceId: begun?.workspaceId });
    try {
      const result = await run({
        onProgress: ({ sentBytes, totalBytes }) => {
          this.#change(id, { done: sentBytes, total: totalBytes });
        },
        onHeld: (held) => {
          if (stop.signal.aborted) return;
          this.#change(id, { finishing: held || undefined });
          if (held) this.#say(id);
        },
        signal: stop.signal,
      });
      if (stop.signal.aborted || this.#purged.has(id)) return undefined;
      const note = told?.(result);
      this.#change(id, { finished: true, finishing: undefined, note });
      this.#say(id);
      if (note === undefined) this.#goLater(id);
      return result;
    } catch (error) {
      if (this.#purged.has(id)) return undefined;
      if (!stop.signal.aborted) failed(error);
      else if (error instanceof UploadKept && begun) this.#keep(begun);
      return undefined;
    } finally {
      this.#running.delete(id);
      this.#purged.delete(id);
    }
  }

  /** One given up that stays where it went: back in the stack, said, until dismissed. */
  #keep(begun: Transfer): void {
    const kept: Transfer = { ...begun, failure: 'kept', limit: undefined, retry: undefined };
    this.list = [...this.list.filter((one) => one.id !== begun.id), kept];
    this.#say(begun.id);
  }

  #change(id: number, patch: Partial<Omit<Transfer, 'id'>>): void {
    this.list = this.list.map((one) => (one.id === id ? { ...one, ...patch } : one));
  }

  #say(id: number): void {
    const one = this.list.find((each) => each.id === id);
    if (!one) return;
    this.#sayings += 1;
    this.said = [...this.said, { key: this.#sayings, transfer: one }].slice(-SAYINGS_KEPT);
  }

  /** A finished one goes a moment from now, or, the stack held then, a moment after. */
  #goLater(id: number): void {
    clearTimeout(this.#going.get(id));
    this.#going.set(
      id,
      setTimeout(() => {
        if (this.#held()) this.#goLater(id);
        else this.#remove(id);
      }, TRANSFER_STAYS),
    );
  }
}
