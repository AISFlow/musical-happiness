/**
 * Lazy chunks, and what a tab does about a build newer than its own.
 *
 * A build's version is the content hash in the name of its entry script. The
 * page of a build names that script, so a tab reads its own version from the
 * document, and the build writes the same hash to `static/version.json`
 * (`tools/build/version.ts`). The tab asks for that file every `POLL_MS` while
 * it is visible, and whenever a lazy chunk fails to load. A newer build raises
 * `updated.current`: the shell says so, the router's next step is followed by
 * the page loaded anew where it landed, and so is a chunk that failed for it.
 * Both happen once for a version in a tab (`RELOADED`): a server that still
 * gives the old page leaves the reader the banner and no loop. One the reader
 * holds back (unsaved work) and stays from is not counted. The page is
 * loaded anew only when the server, asked again, answers with a newer build,
 * and when every open body has given it what was written: offline, or with
 * writing the server has not taken, even since it answered, the page stays.
 *
 * Whether the page is on its way to another is kept here too, for the checks
 * above and for a read of the API to wait it out (`api/http.ts`). From
 * `beforeunload` until the next page is in its place, WebKit sends no request
 * the page starts: it refuses it at once and tells it on the console as an
 * error ("Fetch API cannot load … due to access control checks."), which
 * Playwright gives a test as an error of the page. A request on its way before
 * is cancelled without a word.
 *
 * A handler that holds the page back (`preventDefault`, unsaved work) only has
 * the browser ask the reader, who may still go: the page is leaving all the
 * same until it is seen to stay. Nothing tells a page that it stays after all
 * (a navigation answered with a download, or with nothing): it is taken to stay
 * when it is shown again (`pageshow`, from the back-forward cache), when the
 * reader acts on it (a press, a key, the focus, the tab shown), or `GRACE_MS`
 * after `beforeunload`. A link to another program (`mailto:`, `tel:`), which
 * Chromium gives a `beforeunload` though the page stays, is no leaving: its
 * click is seen first. The hold is bounded, so a navigation slower than
 * `GRACE_MS` lets the reads go before the next page comes: a longer bound
 * would hold the reads of a page that stays as much longer.
 */

import { readStored, writeStored } from './device-storage.ts';
import { buildUrl, normalizeBasePath } from './logic/urls.ts';

/** The base path the server filled into index.html (`meta[name="fvoci:base"]`); empty at the site root. */
export function readBasePath(document: Document): string {
  const raw = document.querySelector('meta[name="fvoci:base"]')?.getAttribute('content') ?? '';
  // Served as a plain file (the development server), the placeholder is still there.
  return raw.startsWith('{{') ? '' : normalizeBasePath(raw);
}

/** How long a page is taken to be leaving after its `beforeunload`, at most. */
const GRACE_MS = 1_500;
/** How often a visible tab asks for the version of the build the server has. */
const POLL_MS = 60_000;
/** Where the tab keeps the version it was last loaded anew for. */
const RELOADED = 'fvoci:reloaded-for';
/** The schemes a link leaves the page for; any other goes to another program. */
const NAVIGATED = /^(https?|blob|data|file|about):$/;

let leaving = false;
/** In the task of a click on a link that no page answers: its `beforeunload` is no leaving. */
let handedOff = false;
let grace: ReturnType<typeof setTimeout> | undefined;
/** The reads waiting for the page to stay. */
let waiting: (() => void)[] = [];
/** The `beforeunload` of the page's last leaving, read once the handlers after this one are done. */
let unloading: Event | undefined;
/** What `RELOADED` held before this page was loaded anew, while it may yet stay. */
let marked: { before: string | null } | undefined;

function stay(): void {
  leaving = false;
  clearTimeout(grace);
  // Held back (unsaved work) and kept by the reader: it was not loaded anew, so a later
  // step may do it. A loading anew that is only slow keeps its mark, against a loop.
  if (marked && unloading?.defaultPrevented) {
    writeStored(RELOADED, marked.before, 'session');
    marked = undefined;
  }
  unloading = undefined;
  const released = waiting;
  waiting = [];
  for (const release of released) release();
}

if (typeof window !== 'undefined') {
  addEventListener(
    'click',
    (event) => {
      const link =
        event.target instanceof Element ? event.target.closest('a[href], area[href]') : null;
      // A link of a drawing has no scheme to read: it is taken to leave.
      const scheme = (link as Partial<HTMLAnchorElement> | null)?.protocol;
      if (!scheme || NAVIGATED.test(scheme)) return;
      handedOff = true;
      setTimeout(() => {
        handedOff = false;
      });
    },
    true,
  );
  addEventListener('beforeunload', (event) => {
    if (handedOff) return;
    unloading = event;
    leaving = true;
    clearTimeout(grace);
    grace = setTimeout(stay, GRACE_MS);
  });
  // Hidden for good or kept in the back-forward cache: leaving until it is shown again.
  addEventListener('pagehide', () => {
    leaving = true;
    clearTimeout(grace);
  });
  for (const seen of ['pageshow', 'pointerdown', 'keydown']) {
    addEventListener(seen, stay, true);
  }
  // The window's own focus: an element's focus, heard in the capture phase, is no sign.
  addEventListener('focus', stay);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') stay();
  });
}

/**
 * None while the page stays; while it is on its way to another, a promise that
 * settles when it stays after all, and never if it goes.
 */
export function untilStaying(): Promise<void> | undefined {
  if (!leaving) return undefined;
  return new Promise((resolve) => {
    waiting.push(resolve);
  });
}

interface OpenBody {
  settle: () => Promise<boolean>;
  holdsWriting: () => boolean;
}

// eslint-disable-next-line svelte/prefer-svelte-reactivity -- internal callback registry, not read in templates
const openBodies = new Set<OpenBody>();

/**
 * Registers an open body, whose `settle` sends what was written and answers
 * whether the server has all of it, so that it settles before the page goes;
 * `holdsWriting` says whether it holds writing the server has not taken, now.
 */
export function registerActiveBodySettler(
  settle: () => Promise<boolean>,
  holdsWriting: () => boolean,
): () => void {
  const body = { settle, holdsWriting };
  openBodies.add(body);
  return () => {
    openBodies.delete(body);
  };
}

/** Settles every open body (`DocRoom.settle()`): true when the server has all of each. */
export async function settleActiveBodies(): Promise<boolean> {
  const settled = await Promise.allSettled([...openBodies].map((body) => body.settle()));
  return settled.every((body) => body.status === 'fulfilled' && body.value);
}

/**
 * The version of the build a page runs: the content hash its entry script is
 * named by. None for a document that is not the app's page (the viewer's frame).
 */
function versionOf(page: ParentNode): string | undefined {
  const entry = page.querySelector('script[type="module"][src]')?.getAttribute('src') ?? '';
  return /\/index-(\w+)\.js$/.exec(entry)?.[1];
}

/** How long the tab waits for the server to say its version: no answer by then is none. */
const ASK_MS = 5_000;

/** The version of the build the server has; none without an answer. */
async function askVersion(): Promise<string | undefined> {
  const given = new AbortController();
  const deadline = setTimeout(() => {
    given.abort();
  }, ASK_MS);
  try {
    const response = await fetch(buildUrl('/static/version.json', readBasePath(document)), {
      cache: 'no-store',
      signal: given.signal,
    });
    if (!response.ok) return undefined;
    const read: unknown = await response.json();
    if (typeof read !== 'object' || read === null || !('version' in read)) return undefined;
    return typeof read.version === 'string' ? read.version : undefined;
  } catch {
    // No connection, no answer in time, or one that is no JSON: nothing is known of another build.
    return undefined;
  } finally {
    clearTimeout(deadline);
  }
}

class StaleBuildState {
  detected = $state(false);
  /** The version the server last answered with when it was not the page's. */
  live: string | undefined;
  #checking: Promise<boolean> | undefined;

  /**
   * Whether the server has a build other than the page's, asked now (once at a
   * time): a build newer again is seen, though one was before. An answer of the
   * page's own build, or none, leaves what is known as it was.
   */
  check(): Promise<boolean> {
    if (leaving || typeof document === 'undefined') return Promise.resolve(false);
    this.#checking ??= this.#probe().finally(() => {
      this.#checking = undefined;
    });
    return this.#checking;
  }

  async #probe(): Promise<boolean> {
    const own = versionOf(document);
    if (!own) return false;
    const live = await askVersion();
    if (live === undefined || live === own) return false;
    if (!this.detected) await settleActiveBodies();
    this.live = live;
    this.detected = true;
    return true;
  }

  /** Asks every `POLL_MS` while the tab is visible. */
  watch(): void {
    setInterval(() => {
      if (document.visibilityState === 'visible') void this.check();
    }, POLL_MS);
  }
}

export const staleBuild = new StaleBuildState();

/** Whether the server has a build newer than the one this tab runs. */
export const updated = {
  get current(): boolean {
    return staleBuild.detected;
  },
};

/** Settles any active collaborative bodies, then loads the page anew. */
export async function reloadForNewVersion(): Promise<void> {
  await settleActiveBodies();
  location.reload();
}

/** Runs what loads the page anew once the history is where it is going. */
type WhenSteady = (reload: () => void) => void;

/** The loading anew under way: a later step or failed chunk joins it. */
let reloading: Promise<boolean> | undefined;
/** The last step's: the page is loaded anew where the last step lands. */
let steady: WhenSteady | undefined;
/** What the open bodies answered as each step of the loading anew was taken. */
let taken: Promise<boolean>[] = [];

/**
 * Loads the page anew for a newer build, once for a version in this tab, at
 * the entry the history is on when it goes: a step taken meanwhile, Back
 * included, is where the page comes back. `whenSteady` holds the load until the
 * router's own steps are written. True when the page goes; false when it is
 * going already, when the server, asked again, gives no answer or no newer
 * build, when a body held writing the server has not taken (as a step left it,
 * or as the page would go), when the tab was loaded anew for that version
 * before, or when it cannot keep that it was, and so could not tell a second
 * time from the first.
 */
export function reloadOnce(whenSteady?: WhenSteady): Promise<boolean> {
  if (whenSteady) steady = whenSteady;
  // A step under a known newer build: the bodies are asked now, while what it leaves is
  // still open, so a room it closes answers as it closes.
  if (staleBuild.detected) taken.push(settleActiveBodies());
  reloading ??= loadAnewForNewer().finally(() => {
    reloading = undefined;
    steady = undefined;
    taken = [];
  });
  return reloading;
}

async function loadAnewForNewer(): Promise<boolean> {
  if (!(await staleBuild.check())) return false;
  const live = staleBuild.live;
  if (live === undefined || readStored(RELOADED, 'session') === live) return false;
  taken.push(settleActiveBodies());
  // An array's iterator goes on to what is added: a step taken meanwhile is awaited too.
  for (const answer of taken) {
    if (!(await answer)) return false;
  }
  const asked = taken.length;
  return new Promise((resolve) => {
    const reload = (): void => {
      // A step taken while the history was being written: its answer is not in, so the page
      // stays; and so it does for writing since a body answered, which no answer tells.
      const before = readStored(RELOADED, 'session');
      const goes =
        taken.length === asked &&
        !leaving &&
        ![...openBodies].some((body) => body.holdsWriting()) &&
        writeStored(RELOADED, live, 'session');
      if (goes) {
        marked = { before };
        unloading = undefined;
        location.reload();
      }
      resolve(goes);
    };
    if (steady) steady(reload);
    else reload();
  });
}

/**
 * A lazy chunk failed to load: when a newer build is why, the page is loaded
 * anew (`reloadOnce`). True when it is.
 */
export function noteChunkFailure(): Promise<boolean> {
  return reloadOnce();
}

/** Loads an on-demand helper module, probing for a stale deployment and reporting failures. */
export async function loadModule<M>(
  load: () => Promise<M>,
  onError?: (error: unknown) => void,
): Promise<M | undefined> {
  try {
    return await load();
  } catch (error) {
    void noteChunkFailure();
    onError?.(error);
    return undefined;
  }
}

/** Reactive wrapper for dynamically imported screen, view, or dialog components. */
export class LazyChunk<T> {
  value = $state.raw<T | undefined>(undefined);
  failed = $state(false);
  loading = $state(false);
  readonly #load: () => Promise<{ default: T }>;
  #inflight: Promise<void> | undefined;
  #prefetched = false;
  #wanted = false;

  constructor(load: () => Promise<{ default: T }>) {
    this.#load = load;
  }

  ensure(): void {
    this.#prefetched = true;
    this.#wanted = true;
    if (this.value) return;
    this.failed = false;
    if (this.#inflight) this.loading = true;
    else this.#fetch();
  }

  /**
   * Quietly warms the chunk once on pointer/focus intent without opening any
   * surface or flashing error state. If `ensure()` is called while a prefetch
   * is in flight, it upgrades the existing fetch without duplicating requests.
   */
  prefetch(): void {
    if (this.value || this.#inflight || this.#prefetched || this.failed) return;
    this.#prefetched = true;
    this.#fetch();
  }

  /** Idempotent warmup alias matching `editorChunk.load()` / `viewerChunk.load()`. */
  load(): void {
    this.prefetch();
  }

  /** Retries after a failure while keeping `failed` true until resolved so fallback UI does not flicker. */
  retry(): void {
    this.#prefetched = true;
    this.#wanted = true;
    if (this.value || this.#inflight) return;
    this.#fetch();
  }

  #fetch(): void {
    if (this.#wanted) this.loading = true;
    this.#inflight = this.#load()
      .then((mod) => {
        this.failed = false;
        this.value = mod.default;
      })
      .catch(() => {
        if (this.#wanted) {
          this.failed = true;
          void noteChunkFailure();
        }
      })
      .finally(() => {
        this.loading = false;
        this.#inflight = undefined;
        this.#wanted = false;
      });
  }
}
