/**
 * Chronological multi-entry journals (`ContainerKind::Journal`, `BlockType::JournalEntry`):
 * types for the lazy server/memory clients (`api/journals.ts`, `state/memory/journals.ts`)
 * and reactive store (`state/journal.svelte.ts`).
 */
import { JOURNAL } from '$lib/api/contract-bounds.ts';

import type { DocNode } from '../editor/schema.ts';
import { calendarDate, startOfDay } from '../logic/dates.ts';
import type { Container, ContainerVisibility } from '../logic/wire.ts';
import { browserTimeZone } from '../regional.ts';

import type { ContainerRole } from './backend-model.ts';
import type { BodyVersions } from './body-versions.ts';
import type { Paging } from './trash-reads.ts';
import type { WikiRevisions } from './wiki-revisions-types.ts';

/** Max tags per journal entry, matching `fvoci_model::journal::JOURNAL_ENTRY_MAX_TAGS`. */
export const JOURNAL_MAX_TAGS = JOURNAL.maxTags;

/** Max Unicode scalar values per journal tag (`JOURNAL_ENTRY_TAG_MAX_CHARS`). */
export const JOURNAL_TAG_MAX_CHARS = JOURNAL.tagMaxChars;

/** Max Unicode scalar values for a journal entry title (`JOURNAL_ENTRY_TITLE_MAX_CHARS`). */
export const JOURNAL_TITLE_MAX_CHARS = JOURNAL.titleMaxChars;

/** Default entries fetched per timeline page. */
export const JOURNAL_PAGE_LIMIT = 50;

/** Parameters for creating a new journal container. */
export interface JournalDraft {
  readonly title?: string | undefined;
  readonly description?: string | undefined;
  readonly icon?: string | undefined;
  readonly visibility?: ContainerVisibility | undefined;
  readonly minimumRole?: Exclude<ContainerRole, 'admin'> | undefined;
}

/** One entry row in a journal's reverse-chronological timeline. */
export interface JournalEntrySummary {
  readonly id: string;
  readonly journalId: string;
  readonly title: string;
  readonly recordedAt: number;
  readonly tags: readonly string[];
  readonly previewText: string;
  readonly hasBody: boolean;
  readonly tasksDone: number;
  readonly tasksTotal: number;
  readonly sealCount: number;
  readonly createdBy: string;
  readonly modifiedBy: string;
  readonly createdAt: number;
  readonly updatedAt: number;
}

/** Full journal entry including its collaborative rich-text body. */
export interface JournalEntryDetail {
  readonly id: string;
  readonly journalId: string;
  readonly title: string;
  readonly recordedAt: number;
  readonly tags: readonly string[];
  readonly body: DocNode | null;
  readonly createdBy: string;
  readonly modifiedBy: string;
  readonly createdAt: number;
  readonly updatedAt: number;
}

/** Keyset-paginated slice of journal timeline entries (`(recordedAt DESC, id DESC)`). */
export interface JournalEntriesPage {
  readonly entries: readonly JournalEntrySummary[];
  readonly hasMore: boolean;
  readonly nextBeforeRecordedAt?: number | undefined;
  readonly nextBeforeId?: string | undefined;
}

/** One normalized tag used in a journal with its live entry count. */
export interface JournalTagCount {
  readonly tag: string;
  readonly count: number;
}

/** A deleted entry sitting in a journal's trash. */
export interface DeletedJournalEntry {
  readonly id: string;
  readonly title: string;
  readonly recordedAt: number;
  readonly tags: readonly string[];
  readonly deletedAt: number;
  readonly deletedBy: string;
}

/** Query parameters for `GET /journals/{journalId}/entries`. */
export interface JournalEntriesQuery {
  readonly beforeRecordedAt?: number | undefined;
  readonly beforeId?: string | undefined;
  readonly limit?: number | undefined;
  readonly from?: number | undefined;
  readonly to?: number | undefined;
  readonly tag?: string | undefined;
}

/** Payload for creating a journal entry. */
export interface NewJournalEntryDraft {
  readonly title?: string | undefined;
  readonly recordedAt?: number | undefined;
  readonly tags?: readonly string[] | undefined;
  readonly body?: DocNode | null | undefined;
}

/** Partial update for a journal entry. */
export interface JournalEntryPatch {
  readonly title?: string | undefined;
  readonly recordedAt?: number | undefined;
  readonly tags?: readonly string[] | undefined;
  readonly body?: DocNode | null | undefined;
  readonly readAt?: number | undefined;
}

/** Operations on journals and their chronological entries, loaded lazily. */
export interface Journals {
  readonly bodyVersions: BodyVersions;
  createJournal(workspaceId: string, draft: JournalDraft): Promise<Container>;
  listEntries(journalId: string, query?: JournalEntriesQuery): Promise<JournalEntriesPage>;
  listTags(journalId: string): Promise<JournalTagCount[]>;
  getEntry(journalId: string, entryId: string): Promise<JournalEntryDetail>;
  createEntry(journalId: string, draft: NewJournalEntryDraft): Promise<JournalEntryDetail>;
  patchEntry(
    journalId: string,
    entryId: string,
    patch: JournalEntryPatch,
  ): Promise<JournalEntryDetail>;
  deleteEntry(journalId: string, entryId: string): Promise<void>;
  deletedEntries(journalId: string, paging?: Paging): Promise<DeletedJournalEntry[]>;
  restoreEntry(journalId: string, entryId: string): Promise<JournalEntryDetail>;
}

/** Read-only public-link journal API (`SharedBackend.sharedJournal`). */
export interface SharedJournalApi {
  listEntries(query?: JournalEntriesQuery, signal?: AbortSignal): Promise<JournalEntriesPage>;
  getEntry(entryId: string, signal?: AbortSignal): Promise<JournalEntryDetail>;
  listTags(signal?: AbortSignal): Promise<JournalTagCount[]>;
}

/** Optional journal capability on `Backend`; lazy-loaded so boot carries zero journal code. */
export interface JournalsOfBackend {
  /** Lists readable journals in `workspaceId` without loading the journal screen/store chunk. */
  journalList?(workspaceId: string): Promise<Container[]>;
  /** Lazy loader for journal CRUD & body versions (`api/journals.ts` / `memory/journals.ts`). */
  readonly journals?: () => Promise<Journals>;
  /** Lazy loader for journal entry revision diffing & SHA-256 ELN sealing (`WikiRevisions` surface). */
  readonly journalRevisions?: () => Promise<WikiRevisions>;
  /** Lazy loader for public-link read-only journal access (`SharedBackend`). */
  readonly sharedJournal?: () => Promise<SharedJournalApi>;
}

const DAY_MS = 24 * 60 * 60 * 1000;

/** Inclusive `[from, to]` epoch ms range for a `YYYY-MM` month filter in `timeZone`. */
export function monthBounds(
  month: string,
  timeZone?: string,
): { from: number; to: number } | undefined {
  const match = /^(\d{4})-(\d{2})$/.exec(month);
  if (!match || match[1] === '0000') return undefined;
  const year = Number(match[1]);
  const monthNum = Number(match[2]);
  if (monthNum < 1 || monthNum > 12) return undefined;
  const tz = timeZone || browserTimeZone();
  const from = startOfDay(calendarDate(year, monthNum, 1), tz);
  const to =
    year === 9999 && monthNum === 12
      ? startOfDay(calendarDate(9999, 12, 31), tz) + DAY_MS - 1
      : startOfDay(
          monthNum === 12 ? calendarDate(year + 1, 1, 1) : calendarDate(year, monthNum + 1, 1),
          tz,
        ) - 1;
  return { from, to };
}

/** Whether a journal entry satisfies the active tag and month filters in `timeZone`. */
export function matchesJournalFilters(
  entry: Pick<JournalEntryDetail, 'tags' | 'recordedAt'>,
  tagFilter: string | undefined,
  monthFilter: string,
  timeZone?: string,
): boolean {
  if (tagFilter && !entry.tags.includes(tagFilter)) return false;
  if (monthFilter) {
    const bounds = monthBounds(monthFilter, timeZone);
    if (bounds && (entry.recordedAt < bounds.from || entry.recordedAt > bounds.to)) return false;
  }
  return true;
}

/** Comparator sorting journal entry summaries reverse-chronologically by `(recordedAt DESC, id DESC)`. */
export function compareJournalSummary(a: JournalEntrySummary, b: JournalEntrySummary): number {
  const diff = b.recordedAt - a.recordedAt;
  return diff !== 0 ? diff : b.id.localeCompare(a.id);
}

/** Projects a full `JournalEntryDetail` into its list summary, retaining cached preview counts. */
export function summaryFromJournalDetail(
  detail: JournalEntryDetail,
  prev?: JournalEntrySummary,
): JournalEntrySummary {
  return {
    id: detail.id,
    journalId: detail.journalId,
    title: detail.title,
    recordedAt: detail.recordedAt,
    tags: detail.tags,
    previewText: prev?.previewText ?? '',
    hasBody: detail.body !== null || (prev?.hasBody ?? false),
    tasksDone: prev?.tasksDone ?? 0,
    tasksTotal: prev?.tasksTotal ?? 0,
    sealCount: prev?.sealCount ?? 0,
    createdBy: detail.createdBy,
    modifiedBy: detail.modifiedBy,
    createdAt: detail.createdAt,
    updatedAt: detail.updatedAt,
  };
}
