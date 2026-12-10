/**
 * Lazy server clients for journals (`Backend.journals` -> `ServerJournals`) and
 * journal entry revision diffing / SHA-256 ELN sealing (`Backend.journalRevisions` ->
 * `ServerJournalRevisions`, implementing `WikiRevisions` for `WikiRevisionsDialog`).
 */
import type { Container } from '../logic/wire.ts';
import type {
  BodyVersion,
  BodyVersionContent,
  BodyVersions,
  KeptBodyVersion,
} from '../state/body-versions.ts';
import type {
  DeletedJournalEntry,
  JournalDraft,
  JournalEntriesPage,
  JournalEntriesQuery,
  JournalEntryDetail,
  JournalEntryPatch,
  JournalEntrySummary,
  Journals,
  JournalTagCount,
  NewJournalEntryDraft,
} from '../state/journal-types.ts';
import type { Paging } from '../state/trash-reads.ts';
import type {
  DownloadedReceipt,
  SealVerification,
  WikiRevisionDiff,
  WikiRevisions,
  WikiRevisionSeal,
} from '../state/wiki-revisions-types.ts';

import { bodyOf, containerOf, wireBody, type Schemas } from './convert.ts';
import type { Http, RequestOptions } from './http.ts';
import { underWorkspace, type WorkspacePath } from './requests.ts';

type Ask = <T>(
  path: WorkspacePath,
  params: Record<string, string>,
  options?: RequestOptions,
) => Promise<T>;

type AskBytes = (
  path: WorkspacePath,
  params: Record<string, string>,
  signal?: AbortSignal,
) => Promise<Blob>;

const SEALS_PER_REQUEST = 100;

export function journalSummaryOf(raw: Schemas['JournalEntrySummary']): JournalEntrySummary {
  return {
    id: raw.id,
    journalId: raw.journalId,
    title: raw.title,
    recordedAt: raw.recordedAt,
    tags: raw.tags,
    previewText: raw.previewText,
    hasBody: raw.hasBody,
    tasksDone: raw.tasksDone,
    tasksTotal: raw.tasksTotal,
    sealCount: raw.sealCount,
    createdBy: raw.createdBy,
    modifiedBy: raw.modifiedBy,
    createdAt: raw.createdAt,
    updatedAt: raw.updatedAt,
  };
}

export function journalDetailOf(raw: Schemas['JournalEntry']): JournalEntryDetail {
  return {
    id: raw.id,
    journalId: raw.journalId,
    title: raw.title,
    recordedAt: raw.recordedAt,
    tags: raw.tags,
    body: bodyOf(raw.body),
    createdBy: raw.createdBy,
    modifiedBy: raw.modifiedBy,
    createdAt: raw.createdAt,
    updatedAt: raw.updatedAt,
  };
}

export function journalPageOf(raw: Schemas['JournalEntriesPage']): JournalEntriesPage {
  return {
    entries: raw.entries.map(journalSummaryOf),
    hasMore: raw.hasMore,
    ...(raw.nextBeforeRecordedAt !== undefined
      ? { nextBeforeRecordedAt: raw.nextBeforeRecordedAt }
      : {}),
    ...(raw.nextBeforeId !== undefined ? { nextBeforeId: raw.nextBeforeId } : {}),
  };
}

class ServerJournalBodyVersions implements BodyVersions {
  readonly #ask: Ask;

  constructor(ask: Ask) {
    this.#ask = ask;
  }

  list(journalId: string, entryId: string): Promise<BodyVersion[]> {
    return this.#ask<Schemas['BodyVersion'][]>(
      '/journals/{journalId}/entries/{entryId}/body-versions',
      { journalId, entryId },
    );
  }

  async read(journalId: string, entryId: string, version: number): Promise<BodyVersionContent> {
    const kept = await this.#ask<Schemas['BodyVersionContent']>(
      '/journals/{journalId}/entries/{entryId}/body-versions/{version}',
      { journalId, entryId, version: String(version) },
    );
    return { ...kept, body: bodyOf(kept.body) };
  }

  async restore(journalId: string, entryId: string, version: number): Promise<JournalEntryDetail> {
    const restored = await this.#ask<Schemas['JournalEntry']>(
      '/journals/{journalId}/entries/{entryId}/body-versions/{version}/restore',
      { journalId, entryId, version: String(version) },
      { method: 'POST' },
    );
    return journalDetailOf(restored);
  }

  keep(journalId: string, entryId: string): Promise<KeptBodyVersion> {
    return this.#ask<Schemas['KeptBodyVersion']>(
      '/journals/{journalId}/entries/{entryId}/body-versions',
      { journalId, entryId },
      { method: 'POST' },
    );
  }
}

export class ServerJournals implements Journals {
  readonly #http: Http;
  readonly #ask: Ask;
  readonly #onLearn: (containers: readonly Schemas['Container'][]) => void;
  readonly bodyVersions: BodyVersions;

  constructor(
    http: Http,
    ask: Ask,
    onLearn: (containers: readonly Schemas['Container'][]) => void,
  ) {
    this.#http = http;
    this.#ask = ask;
    this.#onLearn = onLearn;
    this.bodyVersions = new ServerJournalBodyVersions(ask);
  }

  async createJournal(workspaceId: string, draft: JournalDraft): Promise<Container> {
    const body: Schemas['NewJournal'] = {
      ...(draft.title !== undefined ? { title: draft.title } : {}),
      ...(draft.description !== undefined ? { description: draft.description } : {}),
      ...(draft.icon !== undefined ? { icon: draft.icon } : {}),
      ...(draft.visibility !== undefined ? { visibility: draft.visibility } : {}),
      ...(draft.minimumRole !== undefined ? { minimumRole: draft.minimumRole } : {}),
    };
    const made = await this.#http.request<Schemas['Container']>(
      underWorkspace('/journals'),
      { workspaceId },
      { method: 'POST', json: body },
    );
    this.#onLearn([made]);
    return containerOf(made);
  }

  async listEntries(
    journalId: string,
    query: JournalEntriesQuery = {},
  ): Promise<JournalEntriesPage> {
    const raw = await this.#ask<Schemas['JournalEntriesPage']>(
      '/journals/{journalId}/entries',
      { journalId },
      {
        query: {
          beforeRecordedAt: query.beforeRecordedAt,
          beforeId: query.beforeId,
          limit: query.limit,
          from: query.from,
          to: query.to,
          tag: query.tag,
        },
      },
    );
    return journalPageOf(raw);
  }

  listTags(journalId: string): Promise<JournalTagCount[]> {
    return this.#ask<Schemas['JournalTagCount'][]>('/journals/{journalId}/tags', { journalId });
  }

  async getEntry(journalId: string, entryId: string): Promise<JournalEntryDetail> {
    const raw = await this.#ask<Schemas['JournalEntry']>(
      '/journals/{journalId}/entries/{entryId}',
      { journalId, entryId },
    );
    return journalDetailOf(raw);
  }

  async createEntry(journalId: string, draft: NewJournalEntryDraft): Promise<JournalEntryDetail> {
    const json: Schemas['NewJournalEntry'] = {
      ...(draft.title !== undefined ? { title: draft.title } : {}),
      ...(draft.recordedAt !== undefined ? { recordedAt: draft.recordedAt } : {}),
      ...(draft.tags !== undefined ? { tags: [...draft.tags] } : {}),
      ...(draft.body !== undefined ? { body: draft.body && wireBody(draft.body) } : {}),
    };
    const raw = await this.#ask<Schemas['JournalEntry']>(
      '/journals/{journalId}/entries',
      { journalId },
      { method: 'POST', json },
    );
    return journalDetailOf(raw);
  }

  async patchEntry(
    journalId: string,
    entryId: string,
    patch: JournalEntryPatch,
  ): Promise<JournalEntryDetail> {
    const json: Schemas['JournalEntryPatch'] = {
      ...(patch.title !== undefined ? { title: patch.title } : {}),
      ...(patch.recordedAt !== undefined ? { recordedAt: patch.recordedAt } : {}),
      ...(patch.tags !== undefined ? { tags: [...patch.tags] } : {}),
      ...(patch.body !== undefined ? { body: patch.body && wireBody(patch.body) } : {}),
      ...(patch.readAt !== undefined ? { readAt: patch.readAt } : {}),
    };
    const raw = await this.#ask<Schemas['JournalEntry']>(
      '/journals/{journalId}/entries/{entryId}',
      { journalId, entryId },
      { method: 'PATCH', json },
    );
    return journalDetailOf(raw);
  }

  async deleteEntry(journalId: string, entryId: string): Promise<void> {
    await this.#ask(
      '/journals/{journalId}/entries/{entryId}',
      { journalId, entryId },
      { method: 'DELETE' },
    );
  }

  deletedEntries(journalId: string, paging?: Paging): Promise<DeletedJournalEntry[]> {
    return this.#ask<Schemas['DeletedJournalEntry'][]>(
      '/journals/{journalId}/trash/entries',
      { journalId },
      { query: { page: paging?.page, per_page: paging?.perPage } },
    );
  }

  async restoreEntry(journalId: string, entryId: string): Promise<JournalEntryDetail> {
    const raw = await this.#ask<Schemas['JournalEntry']>(
      '/journals/{journalId}/entries/{entryId}/restore',
      { journalId, entryId },
      { method: 'POST' },
    );
    return journalDetailOf(raw);
  }
}

export class ServerJournalRevisions implements WikiRevisions {
  readonly #ask: Ask;
  readonly #askBytes: AskBytes;

  constructor(ask: Ask, askBytes: AskBytes) {
    this.#ask = ask;
    this.#askBytes = askBytes;
  }

  diff(
    journalId: string,
    entryId: string,
    fromVersion: number,
    toVersion: number,
  ): Promise<WikiRevisionDiff> {
    return this.#ask<Schemas['WikiRevisionDiff']>(
      '/journals/{journalId}/entries/{entryId}/body-versions/{fromVersion}/diff/{toVersion}',
      { journalId, entryId, fromVersion: String(fromVersion), toVersion: String(toVersion) },
    );
  }

  async listSeals(journalId: string, entryId: string): Promise<WikiRevisionSeal[]> {
    const seals: WikiRevisionSeal[] = [];
    let before: number | undefined;
    for (;;) {
      const page = await this.#ask<Schemas['WikiRevisionSeal'][]>(
        '/journals/{journalId}/entries/{entryId}/seals',
        { journalId, entryId },
        { query: { before, limit: SEALS_PER_REQUEST } },
      );
      seals.push(...page);
      const last = page.at(-1);
      if (page.length < SEALS_PER_REQUEST || last === undefined) return seals;
      before = last.version;
    }
  }

  seal(
    journalId: string,
    entryId: string,
    version: number,
    note: string,
  ): Promise<WikiRevisionSeal> {
    const body: Schemas['CreateRevisionSealRequest'] = { note };
    return this.#ask<Schemas['WikiRevisionSeal']>(
      '/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal',
      { journalId, entryId, version: String(version) },
      { method: 'POST', json: body },
    );
  }

  verifySeal(journalId: string, entryId: string, version: number): Promise<SealVerification> {
    return this.#ask<Schemas['SealVerification']>(
      '/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal/verify',
      { journalId, entryId, version: String(version) },
    );
  }

  counterSign(
    journalId: string,
    entryId: string,
    version: number,
    note: string,
  ): Promise<WikiRevisionSeal> {
    const body: Schemas['CounterSignSealRequest'] = { note };
    return this.#ask<Schemas['WikiRevisionSeal']>(
      '/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal/sign-off',
      { journalId, entryId, version: String(version) },
      { method: 'POST', json: body },
    );
  }

  async downloadReceipt(
    journalId: string,
    entryId: string,
    version: number,
  ): Promise<DownloadedReceipt> {
    const bytes = await this.#askBytes(
      '/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal/receipt',
      { journalId, entryId, version: String(version) },
    );
    return { bytes, name: `eln-seal-v${version}.html` };
  }
}
