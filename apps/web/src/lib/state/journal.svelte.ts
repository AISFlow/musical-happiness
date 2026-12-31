/**
 * Reactive store for an open chronological journal (`ContainerKind::Journal`): what every
 * open container has (`ContainerStore`), keyset-paginated reverse-chronological timeline
 * entries (`(recordedAt DESC, id DESC)`), tag & month filters, live WebSocket
 * synchronization, and the currently open `JournalEntryStore`.
 */
import type { Container } from '../logic/wire.ts';

import {
  accessOf,
  containerOnly,
  isBackendError,
  type ContainerRole,
  type DeletedJournalEntry,
  type JournalEntryDetail,
  type JournalEntryPatch,
  type JournalEntrySummary,
  type Journals,
  type JournalTagCount,
  type NewJournalEntryDraft,
  type Paging,
} from './backend.ts';
import type { JournalEntriesPage } from './journal-types.ts';
import {
  applyEntrySealCount,
  applyJournalChange,
  applyJournalDetailToList,
  journalEntriesQuery,
  liveJournalRows,
} from './journal-watch.ts';
import { containerOfWorkspace } from './board-parts.ts';
import { ContainerStore } from './container-store.svelte.ts';
import { JournalEntryStore } from './journal-entry.svelte.ts';
import type { ContainerLooks } from './tree-container.svelte.ts';
import type { ActiveJournal, LoadStatus, Workspace } from './workspace.svelte.ts';

export class JournalStore extends ContainerStore implements ActiveJournal {
  readonly kind = 'journal' as const;
  readonly journalId: string;

  entriesStatus = $state<LoadStatus>('idle');
  loadingMore = $state(false);
  hasMore = $state(false);
  tagFilter = $state<string | undefined>(undefined);
  monthFilter = $state('');

  entries = $state.raw<JournalEntrySummary[]>([]);
  tags = $state.raw<JournalTagCount[]>([]);
  openEntry = $state.raw<JournalEntryStore | undefined>(undefined);

  #nextBeforeRecordedAt: number | undefined;
  #nextBeforeId: string | undefined;
  #entriesSeq = 0;
  #tagsSeq = 0;
  #api: Promise<Journals> | undefined;

  readonly joinable = $derived(
    !this.joining &&
      this.container?.visibility === 'open' &&
      this.role === '' &&
      this.workspace.me !== undefined,
  );
  readonly canManage = $derived(
    this.permissions.canManageVisibility || this.permissions.canManageRoles,
  );
  readonly canDelete = $derived(this.permissions.canDelete);

  constructor(workspace: Workspace, journalId: string) {
    super(workspace, journalId, true);
    this.journalId = journalId;
  }

  get journal(): Container | undefined {
    return this.container;
  }
  set journal(journal: Container | undefined) {
    this.container = journal;
  }
  get containerWorkspaceId(): string | undefined {
    return this.container?.workspaceId;
  }

  api(): Promise<Journals> {
    const loader = this.workspace.backend.journals;
    if (!loader) return Promise.reject(new Error('journals API unavailable'));
    return (this.#api ??= loader().catch((error: unknown) => {
      this.#api = undefined;
      throw error;
    }));
  }

  #markMissing(evict = false): void {
    this.nextReading();
    this.showEntry(undefined);
    if (evict) this.workspace.evictContainer(this.journalId);
    [this.missing, this.status] = [true, 'failed'];
  }
  #applyEntries(page: JournalEntriesPage, tags: JournalTagCount[], tagsSeq: number): void {
    this.entries = [...page.entries];
    this.hasMore = page.hasMore;
    this.#nextBeforeRecordedAt = page.nextBeforeRecordedAt;
    this.#nextBeforeId = page.nextBeforeId;
    if (tagsSeq === this.#tagsSeq) this.tags = tags;
    this.entriesStatus = 'ready';
    const people = page.entries.flatMap((e) => [e.createdBy, e.modifiedBy]).filter(Boolean);
    if (people.length > 0) void this.workspace.learnUsers(people);
  }
  #query(cursor?: { beforeRecordedAt: number; beforeId: string }) {
    return journalEntriesQuery(
      this.tagFilter,
      this.monthFilter,
      this.workspace.regional.timeZone,
      cursor,
    );
  }

  async load(initialEntryId?: string): Promise<void> {
    if (this.isClosed()) return;
    const [reading, entriesSeq] = [this.nextReading(), ++this.#entriesSeq];
    const tagsSeq = ++this.#tagsSeq;
    if (this.status === 'idle') this.#watch();
    [this.status, this.entriesStatus, this.missing] = ['loading', 'loading', false];
    this.loadingMore = false;
    try {
      const backend = this.workspace.backend;
      const permSeq = this.permGate.nextSeq();
      const api = await this.api();
      const [journalLoaded, members, page, tags] = await Promise.all([
        containerOfWorkspace(backend, this.journalId, this.workspace.info?.id, 'journal'),
        backend.members(this.journalId),
        api.listEntries(this.journalId, this.#query()),
        api.listTags(this.journalId),
      ]);
      if (this.isClosed() || reading !== this.currentReading()) return;
      const journal = containerOnly(journalLoaded);
      this.journal = journal;
      this.workspace.receiveContainer(journal);
      this.members = members;
      this.permGate.take(accessOf(journalLoaded), permSeq);
      void this.workspace.learnUsers(members.map((m) => m.userId));
      if (entriesSeq === this.#entriesSeq) this.#applyEntries(page, tags, tagsSeq);
      this.status = 'ready';
      if (initialEntryId) this.showEntry(initialEntryId);
    } catch (error) {
      if (this.isClosed() || reading !== this.currentReading()) return;
      if (isBackendError(error) && (error.status === 404 || error.status === 403)) {
        this.#markMissing();
        return;
      }
      this.workspace.report('load', error);
      this.status = 'failed';
    }
  }

  async reloadEntries(): Promise<void> {
    if (this.isClosed()) return;
    const [seq, tagsSeq] = [++this.#entriesSeq, ++this.#tagsSeq];
    [this.entriesStatus, this.loadingMore] = ['loading', false];
    try {
      const api = await this.api();
      const [page, tags] = await Promise.all([
        api.listEntries(this.journalId, this.#query()),
        api.listTags(this.journalId),
      ]);
      if (this.isClosed() || seq !== this.#entriesSeq) return;
      this.#applyEntries(page, tags, tagsSeq);
    } catch (error) {
      if (this.isClosed() || seq !== this.#entriesSeq) return;
      this.workspace.report('load', error);
      this.entriesStatus = 'failed';
    }
  }

  async loadMore(): Promise<void> {
    if (this.isClosed() || !this.hasMore || this.loadingMore) return;
    // The cursor is of the rows before a reload, which brings its own; one that failed goes first.
    if (this.entriesStatus === 'loading') return;
    if (this.entriesStatus === 'failed') return this.reloadEntries();
    const [beforeRecordedAt, beforeId] = [this.#nextBeforeRecordedAt, this.#nextBeforeId];
    if (beforeRecordedAt === undefined || !beforeId) return;
    const seq = this.#entriesSeq;
    this.loadingMore = true;
    try {
      const api = await this.api();
      const page = await api.listEntries(
        this.journalId,
        this.#query({ beforeRecordedAt, beforeId }),
      );
      if (this.isClosed() || seq !== this.#entriesSeq) return;
      const added = page.entries.filter((e) => !this.entries.some((seen) => seen.id === e.id));
      this.entries = [...this.entries, ...added];
      this.hasMore = page.hasMore;
      this.#nextBeforeRecordedAt = page.nextBeforeRecordedAt;
      this.#nextBeforeId = page.nextBeforeId;
    } catch (error) {
      if (!this.isClosed() && seq === this.#entriesSeq) this.workspace.report('load', error);
    } finally {
      if (!this.isClosed() && seq === this.#entriesSeq) this.loadingMore = false;
    }
  }

  setTagFilter(tag: string | undefined): void {
    const next = tag || undefined;
    if (this.tagFilter === next) return;
    this.tagFilter = next;
    void this.reloadEntries();
  }
  setMonthFilter(month: string): void {
    if (this.monthFilter === month) return;
    this.monthFilter = month;
    void this.reloadEntries();
  }
  clearFilters(): void {
    if (!this.tagFilter && !this.monthFilter) return;
    [this.tagFilter, this.monthFilter] = [undefined, ''];
    void this.reloadEntries();
  }

  showEntry(entryId: string | undefined): void {
    if (this.openEntry?.entryId === entryId) return;
    this.openEntry?.close();
    if (!entryId) {
      this.openEntry = undefined;
      return;
    }
    const existing = this.entries.find((e) => e.id === entryId);
    const store = new JournalEntryStore(this, entryId, existing);
    this.openEntry = store;
    void store.load();
  }

  createEntry(draft: NewJournalEntryDraft = {}): Promise<JournalEntryDetail | undefined> {
    return this.#write((api) => api.createEntry(this.journalId, draft));
  }

  patchEntry(entryId: string, patch: JournalEntryPatch): Promise<JournalEntryDetail | undefined> {
    return this.#write(
      (api) => api.patchEntry(this.journalId, entryId, patch),
      patch.tags !== undefined,
    );
  }

  restoreEntry(entryId: string): Promise<JournalEntryDetail | undefined> {
    return this.#write((api) => api.restoreEntry(this.journalId, entryId));
  }

  /** Sends a write of one entry and shows what came of it; one refused is told and gives nothing. */
  async #write(
    send: (api: Journals) => Promise<JournalEntryDetail>,
    changesTags = true,
  ): Promise<JournalEntryDetail | undefined> {
    try {
      const api = await this.api();
      const written = await this.writeJoined(() => send(api));
      if (this.isClosed()) return written;
      this.receiveEntryDetail(written);
      if (changesTags) void this.#refreshTags();
      return written;
    } catch (error) {
      this.workspace.report('save', error);
      return undefined;
    }
  }

  async deleteEntry(entryId: string): Promise<boolean> {
    try {
      const api = await this.api();
      await this.writeJoined(() => api.deleteEntry(this.journalId, entryId));
      if (this.isClosed()) return true;
      this.entries = this.entries.filter((e) => e.id !== entryId);
      if (this.openEntry?.entryId === entryId) this.openEntry.markRemoved('reader');
      void this.#refreshTags();
      return true;
    } catch (error) {
      this.workspace.report('save', error);
      return false;
    }
  }

  async deletedEntries(paging?: Paging): Promise<DeletedJournalEntry[]> {
    const api = await this.api();
    return api.deletedEntries(this.journalId, paging);
  }

  receiveEntryDetail(detail: JournalEntryDetail): void {
    this.entries = applyJournalDetailToList(
      this.entries,
      detail,
      this.tagFilter,
      this.monthFilter,
      this.workspace.regional.timeZone,
    );
    if (this.openEntry?.entryId === detail.id) this.openEntry.applyDetail(detail);
  }

  noteEntrySealed(
    entryId: string,
    opts: { isNew: boolean; knownTotal?: number | undefined },
  ): void {
    this.entries = applyEntrySealCount(this.entries, entryId, opts);
  }

  async changeJournal(looks: ContainerLooks): Promise<boolean> {
    try {
      const updated = await this.workspace.backend.patchContainer(this.journalId, looks);
      if (!this.isClosed()) {
        this.journal = updated;
        this.workspace.receiveContainer(updated);
      }
      return true;
    } catch (error) {
      this.workspace.report('save', error);
      return false;
    }
  }

  async join(): Promise<boolean> {
    if (this.joining) return false;
    this.joining = true;
    try {
      const member = await this.workspace.backend.joinContainer(this.journalId);
      if (this.isClosed()) return false;
      this.members = [...this.members.filter((m) => m.userId !== member.userId), member];
      const permSeq = this.permGate.nextSeq();
      const perms = await this.workspace.backend.myPermissions(this.journalId);
      if (!this.isClosed()) this.permGate.take(perms, permSeq);
      return true;
    } catch (error) {
      this.workspace.report('save', error);
      return false;
    } finally {
      this.joining = false;
    }
  }

  override async setOpen(open: boolean): Promise<void> {
    await this.changeJournal({ visibility: open ? 'open' : 'private' });
  }
  override async setMinimumRole(role: ContainerRole): Promise<void> {
    await this.changeJournal({ minimumRole: role });
  }
  settleBody(): Promise<void> {
    return this.openEntry ? this.openEntry.settleBody() : Promise.resolve();
  }

  async #refreshTags(): Promise<void> {
    const seq = ++this.#tagsSeq;
    try {
      const api = await this.api();
      const tags = await api.listTags(this.journalId);
      if (!this.isClosed() && seq === this.#tagsSeq) this.tags = tags;
    } catch (error) {
      if (!this.isClosed() && seq === this.#tagsSeq) this.workspace.report('load', error);
    }
  }

  #watch(): void {
    const hooks = {
      refreshPermissions: () => void this.permGate.refresh(),
      markMissing: (evict = false) => {
        this.#markMissing(evict);
      },
      refreshTags: () => void this.#refreshTags(),
      refreshRows: liveJournalRows(this, {
        reading: () => this.#entriesSeq,
        take: (page, tags) => {
          this.#applyEntries(page, tags, ++this.#tagsSeq);
        },
      }),
    };
    this.beginWatch((change) => {
      if (!this.isClosed()) applyJournalChange(this, hooks, change);
    });
  }

  override close(): void {
    super.close();
    this.#entriesSeq += 1;
    this.showEntry(undefined);
  }
}
