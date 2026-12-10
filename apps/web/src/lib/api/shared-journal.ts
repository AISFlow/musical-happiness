/**
 * Lazy read-only public-link client for shared journals (`/shared/{containerId}/journal/...`).
 */
import type {
  JournalEntriesPage,
  JournalEntriesQuery,
  JournalEntryDetail,
  JournalTagCount,
  SharedJournalApi,
} from '../state/journal-types.ts';

import { type Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { journalDetailOf, journalPageOf } from './journals.ts';

export function sharedJournalOf(
  http: Http,
  containerId: string,
  readToken: string,
): SharedJournalApi {
  return {
    listEntries: (query, signal) =>
      sharedJournalEntries(http, containerId, readToken, query, signal),
    getEntry: (entryId, signal) =>
      sharedJournalEntry(http, containerId, entryId, readToken, signal),
    listTags: (signal) => sharedJournalTags(http, containerId, readToken, signal),
  };
}

export async function sharedJournalEntries(
  http: Http,
  containerId: string,
  readToken: string,
  query: JournalEntriesQuery = {},
  signal?: AbortSignal,
): Promise<JournalEntriesPage> {
  const raw = await http.request<Schemas['JournalEntriesPage']>(
    '/api/v1/shared/{containerId}/journal/entries',
    { containerId },
    {
      query: {
        readToken,
        beforeRecordedAt: query.beforeRecordedAt,
        beforeId: query.beforeId,
        limit: query.limit,
        from: query.from,
        to: query.to,
        tag: query.tag,
      },
      ...(signal ? { signal } : {}),
    },
  );
  return journalPageOf(raw);
}

export async function sharedJournalEntry(
  http: Http,
  containerId: string,
  entryId: string,
  readToken: string,
  signal?: AbortSignal,
): Promise<JournalEntryDetail> {
  const raw = await http.request<Schemas['JournalEntry']>(
    '/api/v1/shared/{containerId}/journal/entries/{entryId}',
    { containerId, entryId },
    { query: { readToken }, ...(signal ? { signal } : {}) },
  );
  return journalDetailOf(raw);
}

export function sharedJournalTags(
  http: Http,
  containerId: string,
  readToken: string,
  signal?: AbortSignal,
): Promise<JournalTagCount[]> {
  return http.request<Schemas['JournalTagCount'][]>(
    '/api/v1/shared/{containerId}/journal/tags',
    { containerId },
    { query: { readToken }, ...(signal ? { signal } : {}) },
  );
}
