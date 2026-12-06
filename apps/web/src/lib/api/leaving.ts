/**
 * Whether the page is on its way to another, for a read of the API to wait it
 * out (`http.ts`). From `beforeunload` until the next page is in its place,
 * WebKit sends no request the page starts: it refuses it at once and tells it
 * on the console as an error ("Fetch API cannot load … due to access control
 * checks."), which Playwright gives a test as an error of the page. A request
 * on its way before is cancelled without a word. A read asked for meanwhile
 * (the sidebar read again after a message of the live connection, say) is of
 * no use to a page that goes: held back, it is never sent, or sent once the
 * page stays.
 *
 * A handler that holds the page back (`preventDefault`, unsaved work) only has
 * the browser ask the reader, who may still go: the page is leaving all the
 * same until it is seen to stay.
 *
 * Nothing tells a page that it stays after all (a navigation answered with a
 * download, or with nothing): it is taken to stay when it is shown again
 * (`pageshow`, from the back-forward cache), when the reader acts on it (a
 * press, a key, the focus, the tab shown), or `GRACE_MS` after `beforeunload`.
 * A link to another program (`mailto:`, `tel:`), which Chromium gives a
 * `beforeunload` though the page stays, is no leaving: its click is seen first.
 * `chunk-reload.svelte.ts` reckons much the same for itself in the boot, which
 * this module stays out of, though it takes a page held back to stay.
 *
 * The hold is bounded, so a navigation slower than `GRACE_MS` lets the reads go
 * before the next page comes: WebKit then refuses them with the error above,
 * harmless to a page that goes. A longer bound would hold the reads of a page
 * that stays as much longer.
 */

/** How long a page is taken to be leaving after its `beforeunload`, at most. */
const GRACE_MS = 1_500;

/** Whether a leaving is under way: from `beforeunload` until the page is seen to stay. */
let leaving = false;
/** In the task of a click on a link that no page answers: its `beforeunload` is no leaving. */
let handedOff = false;
let grace: ReturnType<typeof setTimeout> | undefined;
/** The reads waiting for the page to stay. */
const waiting = new Set<() => void>();

function stay(): void {
  leaving = false;
  clearTimeout(grace);
  grace = undefined;
  const released = [...waiting];
  waiting.clear();
  for (const release of released) release();
}

/** The schemes a link leaves the page for; any other goes to another program. */
const NAVIGATED = new Set(['http:', 'https:', 'blob:', 'data:', 'file:', 'about:']);

if (typeof window !== 'undefined') {
  window.addEventListener(
    'click',
    (event) => {
      const link =
        event.target instanceof Element ? event.target.closest('a[href], area[href]') : null;
      if (!(link instanceof HTMLAnchorElement || link instanceof HTMLAreaElement)) return;
      if (NAVIGATED.has(link.protocol)) return;
      handedOff = true;
      setTimeout(() => {
        handedOff = false;
      });
    },
    true,
  );
  window.addEventListener('beforeunload', () => {
    if (handedOff) return;
    leaving = true;
    clearTimeout(grace);
    grace = setTimeout(stay, GRACE_MS);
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
  if (!leaving) return undefined;
  return new Promise((resolve) => {
    waiting.add(resolve);
  });
}
