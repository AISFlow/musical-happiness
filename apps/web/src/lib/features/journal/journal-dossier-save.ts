/**
 * Entries of a journal as a file the reader saves, fetched when they ask for one: a dossier in
 * Markdown or an index in CSV (logic/journal-dossier.ts). Every text is read anew for it, and
 * when one or what it links to cannot be, nothing is saved: a hole in a record would not show.
 */
import {
  buildAttachmentLookup,
  collectAttachmentFileIds,
} from '$lib/editor/attachments-markdown.ts';
import { fileUrl } from '$lib/editor/files.ts';
import { markdownCopyOf, type CopyNames } from '$lib/editor/markdown-copy.ts';
import { bodyOfDoc } from '$lib/editor/room-body.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { csvBlob, csvText } from '$lib/logic/csv.ts';
import type { CalendarDate } from '$lib/logic/dates.ts';
import {
  dossierBlocks,
  dossierMarkdown,
  dossierRows,
  type DossierEntry,
  type DossierFile,
} from '$lib/logic/journal-dossier.ts';
import { indexEntry, mentionsIn, type EntryFilter } from '$lib/logic/journal-index.ts';
import { fromTitle, markedName, saveBlob } from '$lib/save.ts';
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
  /** Aborted when the journal's screen is gone. */
  readonly signal: AbortSignal;
}

type Read = JournalEntrySummary & Pick<JournalEntryDetail, 'body'>;

/** Every file of the journal by its name, listed once and only for a text that has one. */
type FileNames = (blocks: readonly DocNode[]) => Promise<ReadonlyMap<string, string>>;

function fileNamesOf({ journalId, workspace }: JournalStore): FileNames {
  let listed: Promise<ReadonlyMap<string, string>> | undefined;
  const list = async (): Promise<ReadonlyMap<string, string>> => {
    const files = await workspace.backend.fileVersions?.listFiles(journalId);
    return new Map(files?.map(({ fileId, name }) => [fileId, name]));
  };
  return async (blocks) =>
    collectAttachmentFileIds(blocks).length === 0 ? new Map() : (listed ??= list());
}

/**
 * The text of the open entry as it stands here, what was just typed and a draft of its Markdown
 * source with it: the server stores a text only a while after it was typed.
 */
function openText({ openEntry }: JournalStore): Pick<Read, 'id' | 'body'> | undefined {
  // Puts a draft in the document at once; that the server has it all is not waited for.
  void openEntry?.settleBody();
  const doc = openEntry?.room?.doc;
  if (!openEntry || !doc) return undefined;
  const body = bodyOfDoc(doc);
  if (body === undefined) throw new Error('the open text cannot be read');
  return { id: openEntry.entryId, body };
}

/**
 * Learns what people are called, or fails: `learnUsers` keeps it to itself when nobody answers, and
 * they would read like someone the server leaves out, who is unknown to the reader for good.
 */
type LearnPeople = (userIds: readonly string[]) => Promise<void>;

function peopleOf({ workspace }: JournalStore): LearnPeople {
  const workspaceId = workspace.info?.id;
  const leftOut = new Set<string>();
  const unnamed = (ids: readonly string[]): string[] =>
    workspace.info?.id === workspaceId
      ? ids.filter((id) => !leftOut.has(id) && !workspace.user(id))
      : [];
  return async (userIds) => {
    await workspace.learnUsers(userIds);
    const asked = unnamed(userIds);
    if (!workspaceId || asked.length === 0) return;
    const found = await workspace.backend.usersById(workspaceId, asked);
    const known = new Set(found.map(({ id }) => id));
    for (const id of asked) if (!known.has(id)) leftOut.add(id);
    // Someone left out before, and let in since, is asked for again only as a member.
    await workspace.learnUsers([...known], { members: true });
    if (unnamed(userIds).length > 0) throw new Error('what a person is called has no answer');
  };
}

/** What only a text needs, not a row of the index: that is not kept from its reader for want of it. */
interface TextNames {
  readonly fileNames: FileNames;
  readonly learnPeople: LearnPeople;
}

/** What the texts name, as the reader may see it, and what their files are called. */
interface Names {
  readonly copy: CopyNames;
  readonly fileOf: (id: string) => DossierFile;
}

async function namesFor(
  { workspace }: JournalStore,
  read: readonly Read[],
  inTexts: TextNames | undefined,
): Promise<Names> {
  const titles = referenceTitles(workspace);
  const blocks = read.flatMap(({ body }) => body?.content ?? []);
  const { ids } = mentionsIn(blocks);
  const [files] = await Promise.all([
    inTexts?.fileNames(blocks),
    inTexts?.learnPeople(
      read.flatMap(({ createdBy, body }) => [createdBy, ...mentionedIn(body)]).filter(Boolean),
    ),
    Promise.all(ids.map((id) => titles.seen(id))),
  ]);
  // In the file it would read as one the reader may not see.
  if (ids.some((id) => titles.isUnanswered(id))) throw new Error('a reference has no answer');
  const whole = (href: string | undefined): string | undefined =>
    href && new URL(href, location.href).href;
  return {
    copy: {
      person: (userId) => personOf(workspace, userId),
      page: (id) => {
        const linked = titles.of(id);
        if (!linked) return undefined;
        return { title: linked.title, href: whole(titles.places?.href(linked)) };
      },
      attachments: buildAttachmentLookup([]),
    },
    fileOf: (id) => {
      const name = files?.get(id);
      return name === undefined
        ? { name: m.file_block_missing(), href: undefined }
        : { name, href: whole(fileUrl(id)) };
    },
  };
}

const personOf = (workspace: Workspace, userId: string): string =>
  workspace.userName(userId) ?? m['centerPanel.unknown-user']();

function writtenEntry(
  journal: JournalStore,
  entry: Read,
  { copy, fileOf }: Names,
  format: DossierFormat,
): DossierEntry {
  const blocks = entry.body?.content ?? [];
  const { tags, references } = indexEntry(
    entry,
    mentionsIn(blocks),
    (id) => copy.page(id)?.title.trim() || undefined,
  );
  const at = (moment: number): string =>
    toDateTimeLocal(moment, journal.workspace.regional.timeZone).replace('T', ' ');
  return {
    id: entry.id,
    title: entry.title.trim() || m.journal_entry_untitled(),
    recorded: at(entry.recordedAt),
    updated: at(entry.updatedAt),
    author: entry.createdBy ? personOf(journal.workspace, entry.createdBy) : undefined,
    sealCount: entry.sealCount,
    tags,
    references,
    // A row of the index has no text.
    markdown: format === 'md' ? markdownCopyOf(dossierBlocks(blocks, fileOf), copy).trimEnd() : '',
  };
}

/**
 * The entries as they are written, oldest first; none once `isShown` says the reader has left.
 * A few are read at a time and let go of once written: a text may be megabytes.
 */
async function writtenEntries(
  { journal, entries }: DossierRequest,
  format: DossierFormat,
  isShown: () => boolean,
): Promise<DossierEntry[] | undefined> {
  const open = openText(journal);
  const api = await journal.api();
  const inTexts =
    format === 'md'
      ? { fileNames: fileNamesOf(journal), learnPeople: peopleOf(journal) }
      : undefined;
  const written: DossierEntry[] = [];
  const asked = entries.toReversed();
  for (let from = 0; from < asked.length; from += TEXTS_AT_ONCE) {
    const read = await Promise.all(
      asked.slice(from, from + TEXTS_AT_ONCE).map(async (entry): Promise<Read> => {
        const detail = await api.getEntry(journal.journalId, entry.id);
        const { body } = open?.id === entry.id ? open : detail;
        return { ...entry, ...detail, body: body ?? null };
      }),
    );
    if (!isShown()) return undefined;
    const names = await namesFor(journal, read, inTexts);
    if (!isShown()) return undefined;
    written.push(...read.map((entry) => writtenEntry(journal, entry, names, format)));
  }
  return written;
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

/** Saves the file, and none once the reader has left the journal or may read it no more. */
export async function saveDossier(format: DossierFormat, request: DossierRequest): Promise<void> {
  const { journal, date, signal } = request;
  const isShown = (): boolean =>
    !signal.aborted &&
    journal.workspace.activeContainer === journal &&
    journal.journal !== undefined &&
    !journal.missing;
  const entries = await writtenEntries(request, format, isShown);
  if (!entries) return;
  const title = journal.journal?.title.trim() || m.journal_untitled();
  const file = format === 'md' ? markdownFile(request, title, entries) : csvFile(entries);
  // A long title is cut, and not the date after it.
  const name = `${fromTitle(title) ?? 'journal'}.${format}`;
  saveBlob(
    file,
    markedName(name, (stem) => `${stem} - ${date}`),
  );
}
