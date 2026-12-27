/**
 * Sends the changes that waited, one by one in the order they were made: the next only
 * once the server has answered the one before and it is out of the queue.
 */
import type { FsrsCardView } from '../state/fsrs-types.ts';
import {
  isUnreached,
  type ChangeWaiting,
  type LetGo,
  type OfflineSent,
} from '../state/offline.svelte.ts';
import { anotherAccount, isBackendError, sessionOver } from '../state/problems.ts';

import type { QueueRow } from './tables.ts';

/** Sends one change as `ownerId`; the card as the server has it then, of a review it took. */
export type SendChange = (
  change: ChangeWaiting,
  ownerId: string,
) => Promise<FsrsCardView | undefined>;

export interface WaitingQueue {
  first(): Promise<QueueRow | undefined>;
  /** Takes a change the server has answered out; whether the storage did. */
  done(row: QueueRow, card: FsrsCardView | undefined): Promise<boolean>;
  /** Lets go of all that is of a workspace now closed to the session. */
  leave(workspaceId: string): Promise<LetGo>;
}

/** The lock that keeps two tabs, which both hear of the connection, from sending the same change. */
const LOCK = 'fvoci-offline-send';

/**
 * What a refusal means for the change: `later`, the server did not take it now (no answer,
 * no room, trouble of its own); `closed`, the session or the workspace is (401), or the
 * session is another account's by now, for whom what waits is not; else it is `refused`
 * for good, and would be again.
 */
function verdictOf(error: unknown): 'later' | 'closed' | 'refused' {
  if (!isBackendError(error) || isUnreached(error)) return 'later';
  if (error.status === 401 || anotherAccount(error)) return 'closed';
  return error.status === 408 || error.status === 429 || error.status >= 500 ? 'later' : 'refused';
}

async function sendAll(queue: WaitingQueue, send: SendChange): Promise<OfflineSent> {
  let sent = 0;
  const refused: ChangeWaiting[] = [];
  const closed: unknown[] = [];
  for (let row = await queue.first(); row; row = await queue.first()) {
    let card: FsrsCardView | undefined;
    try {
      card = await send(row.change, row.ownerId);
      sent += 1;
    } catch (error) {
      const verdict = verdictOf(error);
      if (verdict === 'later') break;
      if (verdict === 'closed') {
        closed.push(error);
        if (sessionOver(error) || anotherAccount(error)) break;
        const lost = await queue.leave(row.change.workspaceId);
        if (!lost) break;
        refused.push(...lost);
        continue;
      }
      refused.push(row.change);
    }
    // Still in the queue: sending on would send this one again.
    if (!(await queue.done(row, card))) break;
  }
  return { sent, refused, closed };
}

/** Sends all that waits, or what of it the server takes now; undefined while another tab does. */
export async function sendInOrder(
  queue: WaitingQueue,
  send: SendChange,
): Promise<OfflineSent | undefined> {
  // Only over HTTPS. Without it, two tabs that send at the same moment may both send a review.
  if (!('locks' in navigator)) return sendAll(queue, send);
  return navigator.locks.request(LOCK, { ifAvailable: true }, (lock) =>
    lock ? sendAll(queue, send) : undefined,
  );
}
