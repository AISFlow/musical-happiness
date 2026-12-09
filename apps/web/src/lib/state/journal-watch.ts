/**
 * Pure live-sync dispatcher and filter-aware entry updater for `JournalStore`
 * (`journal.svelte.ts`). Kept separate so `JournalStore` stays concise and
 * focused on reactive state & lifecycle.
 */
import type { Container, ContainerMember } from '../logic/wire.ts';

import type { Change } from './backend.ts';
import type { JournalEntryStore } from './journal-entry.svelte.ts';
import {
  compareJournalSummary,
  JOURNAL_PAGE_LIMIT,
  matchesJournalFilters,
  monthBounds,
  summaryFromJournalDetail,
  type JournalEntriesPage,
  type JournalEntriesQuery,
  type JournalEntryDetail,
  type JournalEntrySummary,
  type Journals,
  type JournalTagCount,
} from './journal-types.ts';
import type { Workspace } from './workspace.svelte.ts';

/** The most rows one request of a live re-read asks for: the server's `limit` cap. */
const ROWS_PER_REQUEST = 100;

/** Where a page of the timeline starts: after the row of `beforeRecordedAt` and `beforeId`. */
export interface JournalCursor {
  readonly beforeRecordedAt: number;
  readonly beforeId: string;
}

/** Builds the keyset/filter query for `listEntries`. */
export function journalEntriesQuery(
  tagFilter: string | undefined,
  monthFilter: string,
  timeZone: string | undefined,
  cursor?: JournalCursor,
  limit = JOURNAL_PAGE_LIMIT,
): JournalEntriesQuery {
  const bounds = monthBounds(monthFilter, timeZone);
  return {
    limit,
    ...(cursor ?? {}),
    ...(tagFilter ? { tag: tagFilter } : {}),
    ...(bounds ?? {}),
  };
}

export interface JournalWatchStore {
  readonly workspace: Workspace;
  readonly journalId: string;
  journal: Container | undefined;
  missing: boolean;
  entriesStatus: string;
  members: ContainerMember[];
  entries: JournalEntrySummary[];
  readonly tagFilter: string | undefined;
  readonly monthFilter: string;
  openEntry: JournalEntryStore | undefined;
  api(): Promise<Journals>;
  load(initialEntryId?: string): Promise<void>;
  reloadEntries(): Promise<void>;
}

export interface JournalWatchHooks {
  refreshPermissions(): void;
  markMissing(evict?: boolean): void;
  refreshTags(): void;
  /** Re-reads the rows the reader has loaded, as deep as they go (`liveJournalRows`). */
  refreshRows(): void;
}

/** What a live re-read takes of a `JournalStore` beyond its public state. */
export interface JournalRowsHost {
  /** The store's current reading of its timeline; a load, a reload or a filter starts a new one. */
  reading(): number;
  /** Puts the rows, the cursor after them and the tags in place together. */
  take(page: JournalEntriesPage, tags: JournalTagCount[]): void;
}

/**
 * Reads the timeline again from the top, as deep as `loaded` reached, so that a live change
 * keeps the rail where the reader took it: pages of up to 100 rows until one gets to the
 * last loaded row (or to where it would be, if it went) or the timeline ends. The rows come
 * fresh (titles, previews, task counts, seals), entries made since come in their places,
 * and the page's cursor is the one after the last row read.
 */
export async function readJournalWindow(
  list: (limit: number, cursor?: JournalCursor) => Promise<JournalEntriesPage>,
  loaded: readonly JournalEntrySummary[],
): Promise<JournalEntriesPage> {
  const last = loaded.at(-1);
  const want = Math.max(loaded.length, JOURNAL_PAGE_LIMIT);
  const entries: JournalEntrySummary[] = [];
  const seen = new Set<string>();
  let cursor: JournalCursor | undefined;
  for (;;) {
    const left = want - entries.length;
    const page = await list(
      Math.min(left > 0 ? left : JOURNAL_PAGE_LIMIT, ROWS_PER_REQUEST),
      cursor,
    );
    const before = entries.length;
    for (const entry of page.entries) {
      if (seen.has(entry.id)) continue;
      seen.add(entry.id);
      entries.push(entry);
    }
    const end = entries.at(-1);
    const reached = !last || (end !== undefined && compareJournalSummary(end, last) >= 0);
    const { nextBeforeRecordedAt: beforeRecordedAt, nextBeforeId: beforeId } = page;
    if (!page.hasMore || reached || entries.length === before) return { ...page, entries };
    if (beforeRecordedAt === undefined || !beforeId) return { ...page, entries };
    cursor = { beforeRecordedAt, beforeId };
  }
}

/**
 * A live re-read of a journal's loaded rows and its tags (`readJournalWindow`), one at a
 * time: changes that come while one runs ask for one more after it. A load, a reload or a
 * filter that started after the change, or took the rail over while it read, reads the
 * change itself, and what this read is dropped; a page more or a write that moved the rows
 * makes it read again; a timeline still being read is read again from page 1.
 */
export function liveJournalRows(store: JournalWatchStore, host: JournalRowsHost): () => void {
  // `asks` counts what asked for a read (a change, or rows that moved under one).
  let [running, asked, asks] = [false, 0, 0];
  const once = async (): Promise<void> => {
    // A load, a reload or a filter that started after the change was told reads it already.
    if (host.reading() !== asked) return;
    if (store.entriesStatus !== 'ready') return store.reloadEntries();
    const [reading, loaded] = [host.reading(), store.entries];
    const { tagFilter, monthFilter, workspace, journalId } = store;
    const timeZone = workspace.regional.timeZone;
    try {
      const api = await store.api();
      const [page, tags] = await Promise.all([
        readJournalWindow(
          (limit, cursor) =>
            api.listEntries(
              journalId,
              journalEntriesQuery(tagFilter, monthFilter, timeZone, cursor, limit),
            ),
          loaded,
        ),
        api.listTags(journalId),
      ]);
      if (host.reading() !== reading) return;
      if (store.entries === loaded) host.take(page, tags);
      else asks += 1;
    } catch (error) {
      if (host.reading() === reading) store.workspace.report('load', error);
    }
  };
  const drain = async (): Promise<void> => {
    let read = 0;
    while (read !== asks) {
      read = asks;
      await once();
    }
    running = false;
  };
  return () => {
    asked = host.reading();
    asks += 1;
    if (running) return;
    running = true;
    void drain();
  };
}

/** Upserts `detail` when it satisfies active filters, or removes it otherwise. */
export function applyJournalDetailToList(
  entries: readonly JournalEntrySummary[],
  detail: JournalEntryDetail,
  tagFilter: string | undefined,
  monthFilter: string,
  timeZone: string | undefined,
): JournalEntrySummary[] {
  const rest = entries.filter((e) => e.id !== detail.id);
  if (!matchesJournalFilters(detail, tagFilter, monthFilter, timeZone)) return rest;
  const prev = entries.find((e) => e.id === detail.id);
  return [...rest, summaryFromJournalDetail(detail, prev)].sort(compareJournalSummary);
}

/** Updates `sealCount` on `entryId` in `entries` immediately when a revision is sealed. */
export function applyEntrySealCount(
  entries: readonly JournalEntrySummary[],
  entryId: string,
  options: { isNew: boolean; knownTotal?: number | undefined },
): JournalEntrySummary[] {
  return entries.map((e) => {
    if (e.id !== entryId) return e;
    const next =
      options.knownTotal !== undefined
        ? Math.max(e.sealCount, options.knownTotal)
        : options.isNew
          ? e.sealCount + 1
          : e.sealCount;
    return next === e.sealCount ? e : { ...e, sealCount: next };
  });
}

/** Dispatches one container WebSocket `Change` onto a live `JournalStore`. */
export function applyJournalChange(
  store: JournalWatchStore,
  hooks: JournalWatchHooks,
  change: Change,
): void {
  if (change.kind === 'container') {
    const prev = store.journal;
    store.journal = change.container;
    store.workspace.receiveContainer(change.container);
    if (store.missing) void store.load(store.openEntry?.entryId);
    else if (
      prev?.visibility !== change.container.visibility ||
      prev.minimumRole !== change.container.minimumRole
    ) {
      hooks.refreshPermissions();
    }
  } else if (change.kind === 'containerDeleted') {
    hooks.markMissing(true);
  } else if (change.kind === 'journalEntries') {
    if (change.entryIds.length > 0) {
      hooks.refreshRows();
      const activeId = store.openEntry?.entryId;
      if (activeId && change.entryIds.includes(activeId)) void store.openEntry?.refresh();
    }
  } else if (change.kind === 'blocksDeleted') {
    const gone = change.blockIds;
    store.entries = store.entries.filter((e) => !gone.includes(e.id));
    if (store.openEntry && gone.includes(store.openEntry.entryId)) {
      store.openEntry.markRemoved('others');
    }
    if (store.entriesStatus === 'loading') void store.reloadEntries();
    else hooks.refreshTags();
  } else if (change.kind === 'members') {
    store.members = change.members;
    void store.workspace.learnUsers(
      change.members.map((m) => m.userId),
      { members: true },
    );
    hooks.refreshPermissions();
    const meId = store.workspace.me?.id;
    if (
      meId &&
      !change.members.some((m) => m.userId === meId) &&
      store.journal?.visibility === 'private'
    ) {
      hooks.markMissing(true);
    }
  } else if (change.kind === 'workspaceRole') {
    if (change.userId === store.workspace.me?.id) hooks.refreshPermissions();
  } else if (change.kind === 'resync') {
    void store.load(store.openEntry?.entryId);
  }
}
