/**
 * What is kept on this browser for a server backend (`ServerRequests.offline`): the
 * storage (`lib/offline`), and how what waited in it is sent. Fetched as its own chunk
 * once somebody is signed in.
 *
 * The requests are made here, not by the clients of the flashcards and the reader: one of
 * those that finds no connection puts the change in the queue this empties.
 */
import type { SendChange } from '../offline/replay.ts';
import { openVault } from '../offline/vault.ts';
import type { FsrsCardView, FsrsRating } from '../state/fsrs-types.ts';
import type { OfflineVault, ReadingWaiting, ReviewWaiting } from '../state/offline.svelte.ts';

import { FSRS } from './contract-bounds.ts';
import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';

const RATINGS = ['again', 'hard', 'good', 'easy'] as const satisfies readonly FsrsRating[];

/** Sends the changes of one run. */
function newRun(http: Http): SendChange {
  /** How often each card was reviewed, as the server had it as the run came to its workspace. */
  const counted = new Map<string, Map<string, number>>();

  async function countsOf(workspaceId: string, account: string): Promise<Map<string, number>> {
    const known = counted.get(workspaceId);
    if (known) return known;
    // By when they are due, the earliest first: the cards of a deck kept are among the first.
    const { cards } = await http.request<Schemas['FsrsCardList']>(
      underWorkspace('/learning/fsrs/cards'),
      { workspaceId },
      { query: { limit: FSRS.listLimitMax }, account },
    );
    const counts = new Map(cards.map((card) => [card.id, card.reps]));
    counted.set(workspaceId, counts);
    return counts;
  }

  /**
   * Sends a review unless the server has it: its answer may have been lost, and a second
   * review of a card would put it off twice.
   */
  async function review(
    { workspaceId, cardId, rating, reps }: ReviewWaiting,
    account: string,
  ): Promise<FsrsCardView | undefined> {
    const counts = await countsOf(workspaceId, account);
    const now = counts.get(cardId);
    const place = { workspaceId, fsrsCardId: cardId };
    if (now === undefined) {
      // Due later than those listed, so reviewed since; or deleted, which this answers with 404.
      await http.request(underWorkspace('/learning/fsrs/cards/{fsrsCardId}/source'), place, {
        account,
      });
      return undefined;
    }
    if (now > reps) return undefined;
    const json: Schemas['ReviewFsrsCard'] = { rating: RATINGS[(rating - 1) as 0 | 1 | 2 | 3] };
    const { card } = await http.request<Schemas['ReviewedFsrsCard']>(
      underWorkspace('/learning/fsrs/cards/{fsrsCardId}/review'),
      place,
      { method: 'POST', json, account },
    );
    counts.set(card.id, card.reps);
    return card;
  }

  async function reading(
    { workspaceId, itemId, isRead }: ReadingWaiting,
    account: string,
  ): Promise<void> {
    const json: Schemas['PatchReaderItem'] = { isRead };
    await http.request(
      underWorkspace('/reader/items/{readerItemId}'),
      { workspaceId, readerItemId: itemId },
      { method: 'PATCH', json, account },
    );
  }

  return async (change, account) => {
    if (change.kind === 'fsrs_review') return review(change, account);
    await reading(change, account);
    return undefined;
  };
}

export function openOffline(
  http: Http,
  ownerId: string,
  closed: () => void,
): Promise<OfflineVault> {
  return openVault(ownerId, closed, () => newRun(http));
}
