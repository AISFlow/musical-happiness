/**
 * The workspace each user was last in on this browser, so that the root
 * address takes them back to it. Kept per user: someone else signing in
 * here is not taken to (nor told of) a workspace of the one before.
 *
 * Only the identifier is kept. Whether it is still theirs is the backend's
 * say (`Workspace.load` enters it only when it is among their workspaces).
 */
import { forgetStored, readStored, writeStored } from '$lib/device-storage.ts';
import { forgetCommentDrafts } from '$lib/features/card/comment-drafts.ts';
import { QUICK_FILTERS_KEY, quickFilters } from '$lib/state/board-quick.svelte.ts';
import { forgetCopyOut } from '$lib/state/copy-out.svelte.ts';

import { forgetRecentPlaces } from './recent-places.ts';
import { forgetWriteToday } from './write-today.ts';

/**
 * The document studio's keys (lib/file-viewer/studio.ts `STUDIO_KEYS`): its
 * drafts in `localStorage`, its open tabs in `sessionStorage`. Written out
 * rather than imported, so that this module, loaded before signing in, does
 * not fetch the studio's; tests/ui/document-studio/studio-drafts.test.ts
 * checks what of it goes when.
 */
const STUDIO_KEYS = 'fvoci:studio-';
/**
 * A draft of the studio, `fvoci:studio-draft:<user>:<container>:<file>:<version>`
 * (studio-drafts.ts): the reader's own work, and the only copy of it. It
 * stays when a session ends by itself (401), to be offered back once they
 * sign in again; it goes when they sign out, and when someone else signs in
 * on this browser (`forgetStudioDrafts`).
 */
const STUDIO_DRAFTS = `${STUDIO_KEYS}draft:`;

const KEY = 'fvoci:last-workspace:';

/**
 * How each reader looks at each view on this browser (lib/state/view-looks.ts): a
 * calendar's month or week, where a canvas is looked at from; and who this
 * browser is signed in as, which a tab of a session that is over finds gone
 * and so keeps nothing more. All of it goes when anyone signs out, and when
 * an account goes. Written out rather than imported, as `STUDIO_KEYS` is.
 */
const VIEW_KEYS = 'fvoci:view:';
/** Reader marker cleared first so racing tabs cannot resurrect `fvoci:view:` keys. */
const VIEW_READER = `${VIEW_KEYS}reader`;

/**
 * What the hub of today keeps of a reader's day: the plan of each day, `fvoci:day-plan:<user>:
 * <workspace>:<day>` (features/today/day-plan.svelte.ts), and what the focus timer is set on,
 * `fvoci:focus:<user>` (focus-session.svelte.ts). Written out rather than imported, as
 * `STUDIO_KEYS` is; tests/ui/today/forgotten.test.ts has both written and forgotten.
 */
const DAY_PLANS = 'fvoci:day-plan:';
const FOCUS = 'fvoci:focus:';

/** None without storage: the first workspace then. */
export function lastWorkspace(userId: string): string | undefined {
  return readStored(`${KEY}${userId}`) ?? undefined;
}

export function rememberWorkspace(userId: string, workspaceId: string): void {
  writeStored(`${KEY}${userId}`, workspaceId);
}

const PLACE_KEY = 'fvoci:last-place:';

/** The place remembered for the account's hub of today, opened last from that workspace. */
export const TODAY_PLACE = 'today';

/**
 * The board or the wiki each user was last on in a workspace on this
 * browser, or the hub of today (`TODAY_PLACE`): the workspace's address
 * alone takes them back to it, if the sidebar still has it
 * (`WorkspacePane.svelte`).
 */
export function lastPlace(userId: string, workspaceId: string): string | undefined {
  return readStored(`${PLACE_KEY}${userId}:${workspaceId}`) ?? undefined;
}

export function rememberPlace(userId: string, workspaceId: string, boardId: string): void {
  writeStored(`${PLACE_KEY}${userId}:${workspaceId}`, boardId);
}

/**
 * Clears unscoped UI state in `localStorage` on sign-out while preserving per-user workspace memory.
 * The quick filters go too, from storage and from the page: they narrow what the next reader sees;
 * and what each reader opened last, which the search starts with (`recent-places.ts`), and how they
 * looked at each view (`VIEW_KEYS`), and their plans of the day and focus timer (`DAY_PLANS`,
 * `FOCUS`). The studio's open tabs go; its drafts stay (`STUDIO_DRAFTS`).
 */
export function forgetUnscoped(): void {
  quickFilters.forget();
  forgetRecentPlaces();
  forgetCommentDrafts();
  forgetCopyOut();
  forgetWriteToday();
  writeStored(VIEW_READER, null);
  forgetStored(
    (key) =>
      key.startsWith(VIEW_KEYS) ||
      key.startsWith(QUICK_FILTERS_KEY) ||
      key.startsWith(DAY_PLANS) ||
      key.startsWith(FOCUS) ||
      (key.startsWith(STUDIO_KEYS) && !key.startsWith(STUDIO_DRAFTS)),
  );
  // The document studio's open tabs.
  forgetStored((key) => key.startsWith(STUDIO_KEYS), 'session');
}

/**
 * Forgets the studio's drafts kept on this browser: every one (signing out), or all but those of
 * `keep`, the reader signed in now (someone else's left by a session that ended).
 */
export function forgetStudioDrafts(keep?: string): void {
  const own = keep ? `${STUDIO_DRAFTS}${keep}:` : undefined;
  forgetStored((key) => key.startsWith(STUDIO_DRAFTS) && !(own && key.startsWith(own)));
}

/** Forgets every account-scoped identifier kept on this browser for `userId` (on account deletion). */
export function forgetUser(userId: string): void {
  if (!userId) return;
  forgetRecentPlaces();
  writeStored(VIEW_READER, null);
  forgetStored(
    (key) =>
      key === `${KEY}${userId}` ||
      key === `${FOCUS}${userId}` ||
      key.startsWith(`${DAY_PLANS}${userId}:`) ||
      key.startsWith(`${PLACE_KEY}${userId}:`) ||
      key.startsWith(`fvoci:wiki-open:${userId}:`) ||
      key.startsWith(`fvoci:course-open:${userId}:`) ||
      key.startsWith(`${QUICK_FILTERS_KEY}${userId}:`) ||
      key.startsWith(`${STUDIO_DRAFTS}${userId}:`) ||
      key.startsWith(VIEW_KEYS),
  );
}
