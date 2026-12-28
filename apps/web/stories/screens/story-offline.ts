/**
 * The state of a connection that dropped (`Backend.offline`) for the stories that ask for it:
 * the deck shown is a copy of a while ago, one review waits for the connection, and one
 * change was refused. Its storage keeps nothing and sends nothing.
 */
import { Offline, type ChangeWaiting, type OfflineVault } from '$lib/state/offline.svelte.ts';

import { STORY_NOW } from '../fixtures.ts';
import { STORY_TEAM_WS_ID } from './ids.ts';

const MINUTE = 60_000;

const WAITING: readonly ChangeWaiting[] = [
  {
    kind: 'fsrs_review',
    workspaceId: STORY_TEAM_WS_ID,
    cardId: 'fsrs-reviewed-offline',
    rating: 3,
    reps: 2,
    dueAt: STORY_NOW - 60 * MINUTE,
    reviewedAt: STORY_NOW - 12 * MINUTE,
  },
];

const REFUSED: readonly ChangeWaiting[] = [
  {
    kind: 'reader_progress',
    workspaceId: STORY_TEAM_WS_ID,
    itemId: 'reader-item-removed',
    progress: 1,
    isRead: true,
    updatedAt: STORY_NOW - 20 * MINUTE,
  },
];

function idleVault(): OfflineVault {
  const nothing = (): Promise<undefined> => Promise.resolve(undefined);
  const kept = (): Promise<boolean> => Promise.resolve(true);
  return {
    keep: kept,
    copy: nothing,
    // An empty list, as nothing was lost: without one, `Offline` takes the storage for broken.
    forget: () => Promise.resolve([]),
    prune: () => Promise.resolve([]),
    waiting: () => Promise.resolve(WAITING),
    reviewLater: nothing,
    keepCard: kept,
    readLater: nothing,
    keepItem: kept,
    progress: nothing,
    keepProgress: kept,
    send: nothing,
    close: () => undefined,
  };
}

export function createStoryOffline(): Offline {
  const offline = new Offline(() => Promise.resolve(idleVault()));
  // The deck of due cards is kept by its workspace.
  offline.copies.set(STORY_TEAM_WS_ID, STORY_NOW - 26 * MINUTE);
  offline.waiting = WAITING;
  offline.refused = REFUSED;
  return offline;
}
