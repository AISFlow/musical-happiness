/**
 * Lazy chunks, and what a tab does about a build newer than its own.
 *
 * A build's version is the content hash in the name of its entry script. The
 * page of a build names that script, so a tab reads its own version from the
 * document, and the build writes the same hash to `static/version.json`
 * (`tools/build/version.ts`). The tab asks for that file every `POLL_MS` while
 * it is visible, and whenever a lazy chunk fails to load. A newer build raises
 * `updated.current`: the shell says so, the router's next step goes through the
 * server, and a chunk that failed for it loads the page anew. Both happen once
 * for a version in a tab (`RELOADED`): a server that still gives the old page
 * leaves the reader the banner and no loop.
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

function stay(): void {
  leaving = false;
  clearTimeout(grace);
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
  addEventListener('beforeunload', () => {
    if (handedOff) return;
    leaving = true;
    clearTimeout(grace);
    grace = setTimeout(stay, GRACE_MS);
  });
  // Hidden for good or kept in the back-forward cache: leaving until it is shown again.
  addEventListener('pagehide', () => {
    leaving = true;
    clearTimeout(grace);
  });
  for (const seen of ['pageshow', 'focus', 'pointerdown', 'keydown']) {
    addEventListener(seen, stay, true);
  }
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

// eslint-disable-next-line svelte/prefer-svelte-reactivity -- internal callback registry, not read in templates
const bodySettlers = new Set<() => Promise<void>>();

/** Registers an active collaborative body room so its buffered edits settle before reload. */
export function registerActiveBodySettler(settle: () => Promise<void>): () => void {
  bodySettlers.add(settle);
  return () => {
    bodySettlers.delete(settle);
  };
}

/** Flushes all open collaborative Yjs rooms (`DocRoom.settle()`). */
export async function settleActiveBodies(): Promise<void> {
  await Promise.allSettled([...bodySettlers].map((settle) => settle()));
}

/**
 * The version of the build a page runs: the content hash its entry script is
 * named by. None for a document that is not the app's page (the viewer's frame).
 */
function versionOf(page: ParentNode): string | undefined {
  const entry = page.querySelector('script[type="module"][src]')?.getAttribute('src') ?? '';
  return /\/index-(\w+)\.js$/.exec(entry)?.[1];
}

class StaleBuildState {
  detected = $state(false);
  /** The version the server answered with when it was not the page's. */
  live: string | undefined;
  #checking: Promise<boolean> | undefined;

  /** Whether the server has a build newer than the page's; asked once at a time. */
  check(): Promise<boolean> {
    if (this.detected) return Promise.resolve(true);
    if (leaving || typeof document === 'undefined') return Promise.resolve(false);
    this.#checking ??= this.#probe().finally(() => {
      this.#checking = undefined;
    });
    return this.#checking;
  }

  async #probe(): Promise<boolean> {
    const own = versionOf(document);
    if (!own) return false;
    let live: unknown;
    try {
      const response = await fetch(buildUrl('/static/version.json', readBasePath(document)), {
        cache: 'no-store',
      });
      if (!response.ok) return false;
      live = ((await response.json()) as { version?: unknown }).version;
    } catch {
      // No connection, or an answer that is no JSON: nothing is known of another build.
      return false;
    }
    if (typeof live !== 'string' || live === own) return false;
    await settleActiveBodies();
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

/**
 * Has the server give the page of the newer build, by `load` when the page is
 * to come back somewhere else: once for a version in this tab, with the bodies
 * settled first. False when the page is going already, when it was loaded anew
 * for that version before, or when the tab cannot keep that it was, and so
 * could not tell a second time from the first.
 */
export function reloadOnce(load?: () => void): boolean {
  const live = staleBuild.live ?? '';
  if (
    leaving ||
    readStored(RELOADED, 'session') === live ||
    !writeStored(RELOADED, live, 'session')
  ) {
    return false;
  }
  void (load ? settleActiveBodies().then(load) : reloadForNewVersion());
  return true;
}

/**
 * A lazy chunk failed to load: when a newer build is why, the page is loaded
 * anew (`reloadOnce`). True when it is.
 */
export async function noteChunkFailure(): Promise<boolean> {
  return (await staleBuild.check()) && reloadOnce();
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
