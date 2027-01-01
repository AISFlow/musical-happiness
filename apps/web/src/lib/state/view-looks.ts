/**
 * How a reader looks at each view on this device, which is theirs and not
 * the view's: a calendar's month or week (features/views/calendar/period.svelte.ts),
 * where a canvas is looked at from (features/canvas/canvas-state.svelte.ts), and
 * which sidebar categories are folded (features/shell/category-folds.svelte.ts).
 *
 * Kept under the reader and the view (`fvoci:view:<reader>:<what>:<view>`),
 * so that nobody else who signs in on this device reads any of it; and kept
 * only while this device is signed in as that reader (`fvoci:view:reader`,
 * noted as the server tells the page who is signed in), so that a tab left on
 * a session another tab ended, or on one someone else signed in after, keeps
 * nothing more. Signing out, a session that is over and an account that goes
 * forget the family whole, the note of who is signed in with it
 * (app/last-workspace.ts `VIEW_KEYS`). A reader without an account (a public
 * link) keeps nothing: their way of looking lasts for the visit.
 */
import { forgetStored, readStored, writeStored } from '$lib/device-storage.ts';

const LOOKS = 'fvoci:view:';
/** Who this device is signed in as, for the ways of looking it keeps. */
export const VIEW_READER = `${LOOKS}reader`;

/** The account this page last noted: noted once, not again as it is read again. */
let noted: string | undefined;
/** The accounts whose note from this page the browser has kept: not one it had no room for. */
const kept = new Set<string>();
/** Readers who have left in another tab since this page was loaded, or was last signed in on. */
const ended = new Set<string>();
/** Whether another tab has noted a reader, who has not left since, after this page was loaded. */
let isNewerNoted = false;

const SWEEP_SLOT = Symbol.for('fvoci:view:storage-sweep');

function isLocalStorage(area: Storage | null): boolean {
  try {
    return area === window.localStorage;
  } catch {
    return false;
  }
}

function onViewStorage(event: StorageEvent): void {
  if (!isLocalStorage(event.storageArea)) return;
  if (event.key === VIEW_READER && event.newValue !== null) {
    ended.delete(event.newValue);
    isNewerNoted = true;
    return;
  }
  if (event.key === null || (event.key === VIEW_READER && event.newValue === null)) {
    // A newer session already wrote VIEW_READER; ignore this delayed sign-out event.
    if (readStored(VIEW_READER) !== null) return;
    if (event.key === VIEW_READER && event.oldValue) ended.add(event.oldValue);
    if (noted) ended.add(noted);
    isNewerNoted = false;
    forgetStored((key) => key.startsWith(LOOKS));
  }
}

if (typeof window !== 'undefined') {
  const host = window as unknown as Record<symbol, ((event: StorageEvent) => void) | undefined>;
  const previous = host[SWEEP_SLOT];
  if (previous) window.removeEventListener('storage', previous);
  host[SWEEP_SLOT] = onViewStorage;
  window.addEventListener('storage', onViewStorage);
}

/**
 * Notes `me`, the account the server says this page is signed in as, as
 * the reader of this device: once an account. Read again (a profile changed,
 * a screen that comes back), it notes nothing, so that a tab whose session
 * another tab ended does not note itself back after the forget; signing in
 * again loads the page anew (app/sign-in-flow.ts).
 */
export function signedInHere(me: { readonly id: string } | undefined): void {
  if (!me || me.id === noted || ended.has(me.id)) return;
  noted = me.id;
  isNewerNoted = false;
  // Storage off or full: nothing is noted, and no way of looking is kept on this visit.
  if (writeStored(VIEW_READER, me.id)) kept.add(me.id);
}

/**
 * Someone has signed in on this page, which had no account, and it reads theirs next without being
 * loaded anew (app/sign-in-flow.ts): who they are is to be noted, though they may have left in
 * another tab before. An account read before such a sign-out still is not (`signedInHere`).
 */
export function signingInHere(): void {
  ended.clear();
  isNewerNoted = false;
}

/** Whether someone has signed in on another tab since this page was loaded, and has not left. */
export const hasNewerReader = (): boolean => isNewerNoted;

/**
 * Whether `reader`, of whom no note is left (`VIEW_READER`), has signed out since this page was
 * theirs, here or in another tab, or their session is over. An account the browser had no room to
 * note is not taken for gone by that alone.
 */
export function wasSignedInHere(reader: string): boolean {
  return kept.has(reader) || ended.has(reader);
}

/** The key of how `reader` looks at the view `viewId`, by `what` (a calendar's scale, a canvas's viewport). */
export function lookKey(reader: string, what: string, viewId: string): string {
  return `${LOOKS}${reader}:${what}:${viewId}`;
}

/**
 * Keeps `text` (or removes the entry when `text` is `null`), how `reader` looks at
 * `viewId` by `what`, unless the device holds it already: as it holds it now, which
 * another tab may have changed, never as this one last wrote it. Re-checks the reader
 * marker after writing so a tab racing with sign-out or account erasure immediately
 * rolls back instead of resurrecting a key. False when nothing was written: no reader,
 * this device signed in as another since (or signed out), or storage that refused.
 */
export function keepLook(
  reader: string | undefined,
  what: string,
  viewId: string,
  text: string | null,
): boolean {
  if (!reader || readStored(VIEW_READER) !== reader) return false;
  const key = lookKey(reader, what, viewId);
  if (readStored(key) === text) return true;
  if (!writeStored(key, text)) return false;
  if (text !== null && readStored(VIEW_READER) !== reader) {
    writeStored(key, null);
    return false;
  }
  return true;
}
