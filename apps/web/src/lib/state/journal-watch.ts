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
  type JournalEntriesQuery,
  type JournalEntryDetail,
  type JournalEntrySummary,
} from './journal-types.ts';
import type { Workspace } from './workspace.svelte.ts';

/** Builds the keyset/filter query for `listEntries`. */
export function journalEntriesQuery(
  tagFilter: string | undefined,
  monthFilter: string,
  timeZone: string | undefined,
  cursor?: { beforeRecordedAt: number; beforeId: string },
): JournalEntriesQuery {
  const bounds = monthBounds(monthFilter, timeZone);
  return {
    limit: JOURNAL_PAGE_LIMIT,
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
  openEntry: JournalEntryStore | undefined;
  load(initialEntryId?: string): Promise<void>;
  reloadEntries(): Promise<void>;
}

export interface JournalWatchHooks {
  refreshPermissions(): void;
  markMissing(evict?: boolean): void;
  refreshTags(): void;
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
      void store.reloadEntries();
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
