/**
 * How ready an export is to be imported, from its dry run and the authors matched so far: how
 * many of them are, and what its notices are about. It says what to look at first and stands in
 * the way of nothing: an author not matched is imported under the reader's own account.
 *
 * A notice is told by its code, never by its words, which are the server's. What the server says
 * of permissions is what an export links to and does not hold: it stays at the source, to be
 * opened by whoever may open it there.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { ImportWarning, ImportWarningCode } from '$lib/state/import-types.ts';
import type {
  InspectMigrationResponse,
  MigrationWorkspaceMember,
} from '$lib/state/migration-types.ts';

import { filterAuthorMap } from './author-map.ts';

export type NoticeKind = 'brokenLinks' | 'skippedItems' | 'permissions' | 'other';

/** What each code is about; one the server has and this app does not know yet is of the others. */
const KIND_OF: Readonly<Partial<Record<string, NoticeKind>>> = {
  missing_local_asset: 'brokenLinks',
  unresolved_reference: 'brokenLinks',
  closed_item_skipped: 'skippedItems',
  unsupported_entry_skipped: 'skippedItems',
  duplicate_skipped: 'skippedItems',
  external_attachment_linked: 'permissions',
  external_image_linked: 'permissions',
  content_truncated: 'other',
  markdown_degraded: 'other',
  csv_row_warning: 'other',
} satisfies Record<ImportWarningCode, NoticeKind>;

const NAME_OF: Readonly<Record<NoticeKind, () => string>> = {
  brokenLinks: m.migrate_notice_links,
  skippedItems: m.migrate_notice_skipped,
  permissions: m.migrate_notice_source,
  other: m.migrate_notice_other,
};

/**
 * The most authors, and the most notices, a dry run tells of (the server's `MAX_DETECTED_AUTHORS`
 * and `MAX_REPORTED_WARNINGS`). It does not say whether it left any out: where it tells of this
 * many, there may be more.
 */
export const TOLD_AT_MOST = 200;

/** A count as it is said: `200+` where there may be more than was told of. */
export const countOf = (count: number, capped: boolean): string => `${count}${capped ? '+' : ''}`;

export type NoticeCounts = Readonly<Record<NoticeKind, number>>;

/** How many of the notices are about what. */
export function countNotices(notices: readonly Pick<ImportWarning, 'code'>[]): NoticeCounts {
  const counts = { brokenLinks: 0, skippedItems: 0, permissions: 0, other: 0 };
  for (const { code } of notices) counts[KIND_OF[code] ?? 'other'] += 1;
  return counts;
}

export interface NoticeLine {
  readonly kind: NoticeKind;
  readonly name: string;
  readonly count: number;
  readonly text: string;
}

/** The counts in words, those there are none of left out; `capped` where there may be more. */
export function noticeLines(counts: NoticeCounts, capped = false): NoticeLine[] {
  const kinds: readonly NoticeKind[] = ['brokenLinks', 'skippedItems', 'permissions', 'other'];
  return kinds
    .map((kind) => {
      const [name, count] = [NAME_OF[kind](), counts[kind]];
      const text = m.migrate_notice_line({ name, count: countOf(count, capped) });
      return { kind, name, count, text };
    })
    .filter(({ count }) => count > 0);
}

export type ReadinessStatus = 'ready' | 'review_warnings' | 'unmapped_authors';

export interface Scorecard {
  /** Whether authors are matched at all: not in the reader's own space, nor with nobody else there. */
  readonly matchesAuthors: boolean;
  readonly mappedAuthors: number;
  readonly unmappedAuthors: number;
  readonly totalAuthors: number;
  /** Whether the export may have more authors than the dry run tells of: they cannot be matched. */
  readonly authorsCapped: boolean;
  /** Whole percent, never rounded up: 100 is said only where every author is matched. */
  readonly coveragePercent: number;
  readonly notices: NoticeCounts;
  readonly noticesCapped: boolean;
  readonly status: ReadinessStatus;
}

export interface AuthorMapping {
  readonly ownSpace: boolean;
  readonly members: readonly MigrationWorkspaceMember[];
  readonly authorMap: Readonly<Record<string, string>>;
}

/** The authors of the export the reader has matched to a member who is still there. */
export function mappedKeys({ ownSpace, members, authorMap }: AuthorMapping): ReadonlySet<string> {
  return new Set(Object.keys(filterAuthorMap(ownSpace, members, authorMap)));
}

export function scorecardOf(
  inspection: Pick<InspectMigrationResponse, 'detectedAuthors' | 'warnings'>,
  mapping: AuthorMapping,
): Scorecard {
  const { detectedAuthors, warnings } = inspection;
  const mapped = mappedKeys(mapping);
  const totalAuthors = detectedAuthors.length;
  const mappedAuthors = detectedAuthors.filter((author) => mapped.has(author.externalKey)).length;
  const unmappedAuthors = totalAuthors - mappedAuthors;
  const authorsCapped = totalAuthors >= TOLD_AT_MOST;
  const covered = totalAuthors === 0 ? 100 : Math.floor((mappedAuthors * 100) / totalAuthors);
  const matchesAuthors = !mapping.ownSpace && mapping.members.length > 1 && totalAuthors > 0;
  let status: ReadinessStatus = 'ready';
  if (matchesAuthors && (unmappedAuthors > 0 || authorsCapped)) status = 'unmapped_authors';
  else if (warnings.length > 0) status = 'review_warnings';
  return {
    matchesAuthors,
    mappedAuthors,
    unmappedAuthors,
    totalAuthors,
    authorsCapped,
    coveragePercent: authorsCapped ? Math.min(99, covered) : covered,
    notices: countNotices(warnings),
    noticesCapped: warnings.length >= TOLD_AT_MOST,
    status,
  };
}
