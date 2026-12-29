/**
 * Entries of a journal as a file the reader saves, fetched when they ask for one: a dossier in
 * Markdown or an index in CSV (logic/journal-dossier.ts). Every text is read anew for it, and
 * when one or what it links to cannot be, nothing is saved: a hole in a record would not show.
 */
import { resolveAttachmentsForBlocks } from '$lib/editor/attachments-markdown.ts';
import { fileDetails } from '$lib/editor/files.ts';
import { markdownCopyOf, type CopyNames } from '$lib/editor/markdown-copy.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { csvBlob, csvText } from '$lib/logic/csv.ts';
import type { CalendarDate } from '$lib/logic/dates.ts';
import {
  dossierMarkdown,
  dossierRows,
  lowered,
  type DossierEntry,
} from '$lib/logic/journal-dossier.ts';
import { indexEntry, mentionsIn, type EntryFilter } from '$lib/logic/journal-index.ts';
import { fileName, saveBlob } from '$lib/save.ts';
import type { JournalEntryDetail, JournalEntrySummary } from '$lib/state/journal-types.ts';
import type { JournalStore } from '$lib/state/journal.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import { mentionedIn } from '$lib/state/user-names.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { TEXTS_AT_ONCE } from './journal-bodies.svelte.ts';
import { toDateTimeLocal } from './journal-helpers.ts';

export type DossierFormat = 'md' | 'csv';

export interface DossierRequest {
  readonly journal: JournalStore;
  /** The entries shown, latest first. */
  readonly entries: readonly JournalEntrySummary[];
  readonly filter: EntryFilter;
  readonly month: string;
  /** The journal has older entries that are not loaded. */
  readonly isPartial: boolean;
  readonly date: CalendarDate;
}

type Read = JournalEntrySummary & Pick<JournalEntryDetail, 'body'>;

/** The entries with their texts, oldest first; none once the reader has left the journal. */
async function readEntries(
  { journal, entries }: DossierRequest,
  isShown: () => boolean,
): Promise<Read[] | undefined> {
  await journal.settleBody();
  const api = await journal.api();
  const read: Read[] = [];
  const asked = entries.toReversed();
  for (let from = 0; from < asked.length; from += TEXTS_AT_ONCE) {
    const some = asked.slice(from, from + TEXTS_AT_ONCE);
    const details = await Promise.all(some.map(({ id }) => api.getEntry(journal.journalId, id)));
    if (!isShown()) return undefined;
    read.push(
      ...some.map((entry, at) => ({ ...entry, ...details[at], body: details[at]?.body ?? null })),
    );
  }
  return read;
}

/** What a text's people, pages and files are called, the reader's own sight of them. */
async function namesFor(journal: JournalStore, read: readonly Read[]): Promise<CopyNames> {
  const { workspace, journalId } = journal;
  const titles = referenceTitles(workspace);
  const blocks = read.flatMap(({ body }) => body?.content ?? []);
  const { ids } = mentionsIn(blocks);
  const { fileVersions } = workspace.backend;
  const [attachments] = await Promise.all([
    resolveAttachmentsForBlocks(
      fileVersions &&
        (async () =>
          (await fileVersions.listFiles(journalId)).map(({ fileId, name }) => ({
            id: fileId,
            name,
          }))),
      blocks,
      fileDetails,
    ),
    workspace.learnUsers(
      read.flatMap(({ createdBy, body }) => [createdBy, ...mentionedIn(body)]).filter(Boolean),
    ),
    Promise.all(ids.map((id) => titles.seen(id))),
  ]);
  // In the file it would read as one the reader may not see.
  if (ids.some((id) => titles.isUnanswered(id))) throw new Error('a reference has no answer');
  return {
    person: (userId) => personOf(workspace, userId),
    page: (id) => {
      const linked = titles.of(id);
      if (!linked) return undefined;
      const href = titles.places?.href(linked);
      return { title: linked.title, href: href && new URL(href, location.href).href };
    },
    attachments,
  };
}

const personOf = (workspace: Workspace, userId: string): string =>
  workspace.userName(userId) ?? m['centerPanel.unknown-user']();

function writtenEntry(journal: JournalStore, entry: Read, names: CopyNames): DossierEntry {
  const blocks = entry.body?.content ?? [];
  const { tags, references } = indexEntry(
    entry,
    mentionsIn(blocks),
    (id) => names.page(id)?.title.trim() || undefined,
  );
  const at = (moment: number): string =>
    toDateTimeLocal(moment, journal.workspace.regional.timeZone).replace('T', ' ');
  return {
    id: entry.id,
    title: entry.title || m.journal_entry_untitled(),
    recorded: at(entry.recordedAt),
    updated: at(entry.updatedAt),
    author: entry.createdBy ? personOf(journal.workspace, entry.createdBy) : undefined,
    sealCount: entry.sealCount,
    tags,
    references,
    markdown: markdownCopyOf(lowered(blocks), names).trimEnd(),
  };
}

/** What the entries were narrowed by, in words. */
function filterText({ filter, month }: DossierRequest): string {
  const { query, sealed, tags, references } = filter;
  const parts = [
    month,
    query.trim() && `“${query.trim()}”`,
    ...tags.map(({ label }) => `#${label}`),
    ...references.map(({ label }) => `[[${label}]]`),
    sealed ? m.journal_filter_sealed() : '',
  ].filter(Boolean);
  return parts.join(', ') || m.journal_dossier_filter_none();
}

function markdownFile(request: DossierRequest, title: string, entries: DossierEntry[]): Blob {
  const { regional } = request.journal.workspace;
  const facts = [
    m.journal_dossier_exported({ date: request.date }),
    m.journal_dossier_time_zone({ zone: regional.timeZone }),
    m.journal_dossier_filter({ filter: filterText(request) }),
    m.journal_dossier_entries({ count: entries.length }),
    m.journal_entry_sealed_count({
      count: entries.reduce((sum, { sealCount }) => sum + sealCount, 0),
    }),
    ...(request.isPartial ? [m.journal_dossier_partial()] : []),
  ];
  const text = dossierMarkdown(
    { title, facts, entries },
    {
      contents: m.journal_dossier_contents(),
      entries: m.journal_dossier_heading(),
      tagIndex: m.journal_dossier_tag_index(),
      referenceIndex: m.journal_dossier_reference_index(),
      tags: m.journal_entry_tags(),
      references: m.journal_filter_references(),
      author: (name) => m.journal_entry_by({ name }),
      sealed: (count) => m.journal_entry_sealed_count({ count }),
    },
  );
  return new Blob([text], { type: 'text/markdown;charset=utf-8' });
}

const csvFile = (entries: DossierEntry[]): Blob =>
  csvBlob(
    csvText(
      dossierRows(entries, [
        m.journal_dossier_csv_id(),
        m.journal_dossier_csv_date(),
        m.journal_dossier_csv_title(),
        m.journal_dossier_csv_sealed(),
        m.journal_entry_tags(),
        m.journal_filter_references(),
        m.journal_dossier_csv_updated(),
      ]),
    ),
  );

/** Saves the file, and none once the reader has left the journal. */
export async function saveDossier(format: DossierFormat, request: DossierRequest): Promise<void> {
  const { journal, date } = request;
  const isShown = (): boolean => journal.workspace.activeContainer === journal;
  const read = await readEntries(request, isShown);
  if (!read) return;
  const names = await namesFor(journal, read);
  if (!isShown()) return;
  const entries = read.map((entry) => writtenEntry(journal, entry, names));
  const title = journal.journal?.title || m.journal_untitled();
  const file = format === 'md' ? markdownFile(request, title, entries) : csvFile(entries);
  saveBlob(file, fileName(`${title} - ${date}`, `.${format}`, 'journal'));
}
