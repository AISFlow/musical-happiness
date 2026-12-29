/**
 * Reactive store for an open chronological journal (`ContainerKind::Journal`):
 * container metadata, members, permissions, join-on-write, presence, keyset-paginated
 * reverse-chronological timeline entries (`(recordedAt DESC, id DESC)`), tag & month
 * filters, live WebSocket synchronization, and the currently open `JournalEntryStore`.
 */
import type { Container, ContainerMember, MemberRole } from '../logic/wire.ts';

import {
  accessOf,
  containerOnly,
  isBackendError,
  READ_ONLY_PERMISSIONS,
  type Change,
  type ContainerPermissions,
  type ContainerRole,
  type DeletedJournalEntry,
  type JournalEntryDetail,
  type JournalEntryPatch,
  type JournalEntrySummary,
  type Journals,
  type JournalTagCount,
  type MyContainerPermissions,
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
import { containerOfWorkspace, roleOf } from './board-parts.ts';
import { ContainerPresence } from './board-presence.svelte.ts';
import { JournalEntryStore } from './journal-entry.svelte.ts';
import { JoinOnWrite, joinsOnWrite } from './join-on-write.ts';
import { MemberWrites, type Shareable } from './member-writes.ts';
import { noteMembership } from './memberships.svelte.ts';
import { orderMembers } from './order.ts';
import { PermissionsGate } from './permissions-gate.ts';
import type { ContainerLooks } from './tree-container.svelte.ts';
import type { ActiveJournal, LoadStatus, Workspace } from './workspace.svelte.ts';

export class JournalStore implements ActiveJournal, Shareable {
  readonly kind = 'journal' as const;
  readonly workspace: Workspace;
  readonly journalId: string;
  readonly presence: ContainerPresence;

  status = $state<LoadStatus>('idle');
  missing = $state(false);
  joining = $state(false);
  entriesStatus = $state<LoadStatus>('idle');
  loadingMore = $state(false);
  hasMore = $state(false);
  tagFilter = $state<string | undefined>(undefined);
  monthFilter = $state('');

  journal = $state.raw<Container | undefined>(undefined);
  entries = $state.raw<JournalEntrySummary[]>([]);
  tags = $state.raw<JournalTagCount[]>([]);
  openEntry = $state.raw<JournalEntryStore | undefined>(undefined);
  #members = $state.raw<ContainerMember[]>([]);
  #permissions = $state.raw<MyContainerPermissions>(READ_ONLY_PERMISSIONS);
  #awaitingJoin = $state(false);

  #nextBeforeRecordedAt: number | undefined;
  #nextBeforeId: string | undefined;
  #closed = false;
  #loadSeq = 0;
  #entriesSeq = 0;
  #tagsSeq = 0;
  #unlisten: (() => void) | undefined;
  #api: Promise<Journals> | undefined;

  readonly #joiner: JoinOnWrite;
  readonly #permGate: PermissionsGate;
  readonly #people: MemberWrites;

  constructor(workspace: Workspace, journalId: string) {
    this.workspace = workspace;
    this.journalId = journalId;
    this.presence = new ContainerPresence(this);
    this.#permGate = new PermissionsGate({
      read: () => this.workspace.backend.myPermissions(this.journalId),
      isClosed: () => this.#closed,
      currentReading: () => this.#loadSeq,
      apply: (permissions) => {
        this.#permissions = permissions;
      },
    });
    this.#joiner = new JoinOnWrite(this, async () => {
      await this.#refreshPermissions();
    });
    this.#people = new MemberWrites(this);
  }

  get container(): Container | undefined {
    return this.journal;
  }
  set container(value: Container | undefined) {
    this.journal = value;
  }
  get containerId(): string {
    return this.journalId;
  }
  get containerWorkspaceId(): string | undefined {
    return this.journal?.workspaceId;
  }
  get members(): ContainerMember[] {
    return this.#members;
  }

  set members(members: ContainerMember[]) {
    this.#members = members;
    noteMembership(this.workspace, this.journalId, members);
  }

  get orderedMembers(): ContainerMember[] {
    return orderMembers(
      this.#members,
      (id) => this.workspace.userName(id) ?? '',
      this.workspace.locale,
    );
  }
  get role(): MemberRole {
    return roleOf(this.#members.find((m) => m.userId === this.workspace.me?.id));
  }
  get joinable(): boolean {
    return (
      !this.#awaitingJoin &&
      this.journal?.visibility === 'open' &&
      this.role === '' &&
      this.workspace.me !== undefined
    );
  }
  get joinRole(): Exclude<MemberRole, ''> | undefined {
    return this.#permissions.joinRole;
  }
  get joinsOnWrite(): boolean {
    return joinsOnWrite(this.joinable, this.#permissions);
  }
  get shownPermissions(): ContainerPermissions {
    return this.joinsOnWrite && this.#permissions.joinPermissions
      ? this.#permissions.joinPermissions
      : this.#permissions;
  }

  get canEdit(): boolean {
    return this.shownPermissions.canEdit;
  }
  get canManage(): boolean {
    return this.#permissions.canManageVisibility || this.#permissions.canManageRoles;
  }
  get canDelete(): boolean {
    return this.#permissions.canDelete;
  }
  api(): Promise<Journals> {
    const loader = this.workspace.backend.journals;
    if (!loader) return Promise.reject(new Error('journals API unavailable'));
    return (this.#api ??= loader().catch((error: unknown) => {
      this.#api = undefined;
      throw error;
    }));
  }
  writeJoined<T>(write: () => Promise<T>): Promise<T> {
    return this.#joiner.run(this.journalId, write);
  }
  #isClosed(): boolean {
    return this.#closed;
  }

  /** Reads authoritative permissions after a join, keeping the server join offer if refresh fails. */
  async #refreshPermissions(): Promise<void> {
    const permSeq = this.#permGate.nextSeq();
    const fallback: MyContainerPermissions =
      this.#permissions.joinPermissions ?? READ_ONLY_PERMISSIONS;
    // dropped: post-join refresh falls back to server-provided joinPermissions until the next read
    const perms = await this.workspace.backend.myPermissions(this.journalId).catch(() => fallback);
    if (!this.#isClosed()) this.#permGate.take(perms, permSeq);
  }

  #markMissing(evict = false): void {
    this.#loadSeq += 1;
    this.openEntry?.close();
    this.openEntry = undefined;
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
    if (this.#isClosed()) return;
    const [seq, entriesSeq, tagsSeq] = [++this.#loadSeq, ++this.#entriesSeq, ++this.#tagsSeq];
    [this.status, this.entriesStatus, this.missing] = ['loading', 'loading', false];
    this.loadingMore = false;
    this.#watch();
    try {
      const backend = this.workspace.backend;
      const permSeq = this.#permGate.nextSeq();
      const api = await this.api();
      const [journalLoaded, members, page, tags] = await Promise.all([
        containerOfWorkspace(backend, this.journalId, this.workspace.info?.id, 'journal'),
        backend.members(this.journalId),
        api.listEntries(this.journalId, this.#query()),
        api.listTags(this.journalId),
      ]);
      if (this.#isClosed() || seq !== this.#loadSeq) return;
      const journal = containerOnly(journalLoaded);
      this.journal = journal;
      this.workspace.receiveContainer(journal);
      this.members = members;
      this.#permGate.take(accessOf(journalLoaded), permSeq);
      void this.workspace.learnUsers(members.map((m) => m.userId));
      if (entriesSeq === this.#entriesSeq) this.#applyEntries(page, tags, tagsSeq);
      this.status = 'ready';
      if (initialEntryId) this.showEntry(initialEntryId);
    } catch (error) {
      if (this.#isClosed() || seq !== this.#loadSeq) return;
      if (isBackendError(error) && (error.status === 404 || error.status === 403)) {
        this.#markMissing();
        return;
      }
      this.workspace.report('load', error);
      this.status = 'failed';
    }
  }

  async reloadEntries(): Promise<void> {
    if (this.#isClosed()) return;
    const [seq, tagsSeq] = [++this.#entriesSeq, ++this.#tagsSeq];
    [this.entriesStatus, this.loadingMore] = ['loading', false];
    try {
      const api = await this.api();
      const [page, tags] = await Promise.all([
        api.listEntries(this.journalId, this.#query()),
        api.listTags(this.journalId),
      ]);
      if (this.#isClosed() || seq !== this.#entriesSeq) return;
      this.#applyEntries(page, tags, tagsSeq);
    } catch (error) {
      if (this.#isClosed() || seq !== this.#entriesSeq) return;
      this.workspace.report('load', error);
      this.entriesStatus = 'failed';
    }
  }

  async loadMore(): Promise<void> {
    if (this.#isClosed() || !this.hasMore || this.loadingMore) return;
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
      if (this.#isClosed() || seq !== this.#entriesSeq) return;
      const added = page.entries.filter((e) => !this.entries.some((seen) => seen.id === e.id));
      this.entries = [...this.entries, ...added];
      this.hasMore = page.hasMore;
      this.#nextBeforeRecordedAt = page.nextBeforeRecordedAt;
      this.#nextBeforeId = page.nextBeforeId;
    } catch (error) {
      if (!this.#isClosed() && seq === this.#entriesSeq) this.workspace.report('load', error);
    } finally {
      if (!this.#isClosed() && seq === this.#entriesSeq) this.loadingMore = false;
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

  async createEntry(draft: NewJournalEntryDraft = {}): Promise<JournalEntryDetail | undefined> {
    try {
      const api = await this.api();
      const created = await this.writeJoined(() => api.createEntry(this.journalId, draft));
      if (this.#closed) return created;
      this.receiveEntryDetail(created);
      void this.#refreshTags();
      return created;
    } catch (error) {
      this.workspace.report('save', error);
      return undefined;
    }
  }

  async patchEntry(
    entryId: string,
    patch: JournalEntryPatch,
  ): Promise<JournalEntryDetail | undefined> {
    try {
      const api = await this.api();
      const updated = await this.writeJoined(() => api.patchEntry(this.journalId, entryId, patch));
      if (this.#closed) return updated;
      this.receiveEntryDetail(updated);
      if (patch.tags !== undefined) void this.#refreshTags();
      return updated;
    } catch (error) {
      this.workspace.report('save', error);
      return undefined;
    }
  }

  async deleteEntry(entryId: string): Promise<boolean> {
    try {
      const api = await this.api();
      await this.writeJoined(() => api.deleteEntry(this.journalId, entryId));
      if (this.#closed) return true;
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

  async restoreEntry(entryId: string): Promise<JournalEntryDetail | undefined> {
    try {
      const api = await this.api();
      const restored = await this.writeJoined(() => api.restoreEntry(this.journalId, entryId));
      if (this.#closed) return restored;
      this.receiveEntryDetail(restored);
      void this.#refreshTags();
      return restored;
    } catch (error) {
      this.workspace.report('save', error);
      return undefined;
    }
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
      if (!this.#closed) {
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
    this.#awaitingJoin = true;
    try {
      const member = await this.workspace.backend.joinContainer(this.journalId);
      if (this.#isClosed()) return false;
      this.members = [...this.#members.filter((m) => m.userId !== member.userId), member];
      const permSeq = this.#permGate.nextSeq();
      const perms = await this.workspace.backend.myPermissions(this.journalId);
      if (!this.#isClosed()) this.#permGate.take(perms, permSeq);
      return true;
    } catch (error) {
      this.workspace.report('save', error);
      return false;
    } finally {
      [this.joining, this.#awaitingJoin] = [false, false];
    }
  }

  async setOpen(open: boolean): Promise<void> {
    await this.changeJournal({ visibility: open ? 'open' : 'private' });
  }
  async setMinimumRole(role: ContainerRole): Promise<void> {
    await this.changeJournal({ minimumRole: role });
  }
  addMember(userId: string, role: ContainerRole): Promise<void> {
    return this.#people.add(userId, role);
  }
  setMemberRole(userId: string, role: ContainerRole): Promise<void> {
    return this.#people.setRole(userId, role);
  }
  removeMember(userId: string): Promise<void> {
    return this.#people.remove(userId);
  }
  settleBody(): Promise<void> {
    return this.openEntry ? this.openEntry.settleBody() : Promise.resolve();
  }

  async #refreshTags(): Promise<void> {
    const seq = ++this.#tagsSeq;
    try {
      const api = await this.api();
      const tags = await api.listTags(this.journalId);
      if (!this.#closed && seq === this.#tagsSeq) this.tags = tags;
    } catch (error) {
      if (!this.#closed && seq === this.#tagsSeq) this.workspace.report('load', error);
    }
  }

  #watch(): void {
    if (this.#unlisten) return;
    const hooks = {
      refreshPermissions: () => void this.#permGate.refresh(),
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
    this.#unlisten = this.workspace.backend.watchContainer(this.journalId, (change: Change) => {
      if (!this.#closed) applyJournalChange(this, hooks, change);
    });
  }

  close(): void {
    if (this.#closed) return;
    [this.#closed, this.#entriesSeq] = [true, this.#entriesSeq + 1];
    this.#unlisten?.();
    this.#unlisten = undefined;
    this.openEntry?.close();
    this.openEntry = undefined;
  }
}
