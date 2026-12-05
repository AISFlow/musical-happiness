/**
 * Whether the page is on its way to another, for a read of the API to wait it
 * out (`http.ts`). From a `beforeunload` that no handler held back (the browser
 * asking first, `preventDefault`) until the next page is in its place, WebKit
 * sends no request the page starts: it refuses it at once and tells it on the
 * console as an error ("Fetch API cannot load … due to access control checks."),
 * which Playwright gives a test as an error of the page. A request on its way
 * before is cancelled without a word. A read asked for meanwhile (the sidebar
 * read again after a message of the live connection, say) is of no use to a
 * page that goes: held back, it is never sent, or sent once the page stays.
 *
 * Nothing tells a page that it stays after all (a navigation answered with a
 * download, or with nothing): it is taken to stay when it is shown again
 * (`pageshow`, from the back-forward cache), when the reader acts on it (a
 * press, a key, the focus, the tab shown), or `GRACE_MS` after `beforeunload`.
 * `chunk-reload.svelte.ts` reckons the same for itself in the boot, which this
 * module stays out of.
 */

/** How long a page is taken to be leaving after its `beforeunload`, at most. */
const GRACE_MS = 1_500;

/** The `beforeunload` of the leaving under way; none while the page stays. */
let leaving: Event | undefined;
let grace: ReturnType<typeof setTimeout> | undefined;
/** The reads waiting for the page to stay. */
const waiting = new Set<() => void>();

function stay(): void {
  leaving = undefined;
  clearTimeout(grace);
  grace = undefined;
  const released = [...waiting];
  waiting.clear();
  for (const release of released) release();
}

if (typeof window !== 'undefined') {
  window.addEventListener('beforeunload', (event) => {
    leaving = event;
    clearTimeout(grace);
    grace = setTimeout(stay, GRACE_MS);
    // A handler after this one may hold the page back: known once all have run.
    setTimeout(() => {
      if (leaving === event && event.defaultPrevented) stay();
    });
  });
  window.addEventListener('pageshow', stay);
  window.addEventListener('focus', stay);
  window.addEventListener('pointerdown', stay, true);
  window.addEventListener('keydown', stay, true);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') stay();
  });
}

/**
 * None while the page stays; while it is on its way to another, a promise that
 * settles when it stays after all, and never if it goes.
 */
export function untilStaying(): Promise<void> | undefined {
  if (leaving === undefined || leaving.defaultPrevented) return undefined;
  return new Promise((resolve) => {
    waiting.add(resolve);
  });
}
