/**
 * Reactive store for an open chronological journal (`ContainerKind::Journal`):
 * container metadata, members, permissions, join-on-write, presence, keyset-paginated
 * reverse-chronological timeline entries (`(recordedAt DESC, id DESC)`), tag & month
 * filters, live WebSocket synchronization, and the currently open `JournalEntryStore`.
 */
import type { Container, ContainerMember, MemberRole } from '../logic/wire.ts';

import {
  isBackendError,
  permissionsOfRole,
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
  type NewJournalEntryDraft,
  type Paging,
} from './backend.ts';
import {
  compareJournalSummary,
  JOURNAL_PAGE_LIMIT,
  monthBounds,
  summaryFromJournalDetail,
} from './journal-types.ts';
export { monthBounds };
import { containerOfWorkspace, roleOf } from './board-parts.ts';
import { ContainerPresence } from './board-presence.svelte.ts';
import { JournalEntryStore } from './journal-entry.svelte.ts';
import { joinedPermissions, JoinOnWrite, joinsOnWrite } from './join-on-write.ts';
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
  #permissions = $state.raw<ContainerPermissions>(READ_ONLY_PERMISSIONS);
  #awaitingJoin = $state(false);

  #nextBeforeRecordedAt: number | undefined;
  #nextBeforeId: string | undefined;
  #closed = false;
  #loadSeq = 0;
  #entriesSeq = 0;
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
    this.#joiner = new JoinOnWrite(this, async (role) => {
      await this.#refreshPermissions(role);
    });
    this.#people = new MemberWrites(this);
  }

  get container(): Container | undefined {
    return this.journal;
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
      (userId) => this.workspace.userName(userId) ?? '',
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

  get joinsOnWrite(): boolean {
    return joinsOnWrite(this.joinable, this.workspace, this.journal?.minimumRole);
  }

  get shownPermissions(): ContainerPermissions {
    return this.joinsOnWrite
      ? joinedPermissions(this.journal?.minimumRole, this.workspace.info?.role === 'admin')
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

  async #refreshPermissions(fallbackRole: MemberRole): Promise<void> {
    const permSeq = this.#permGate.nextSeq();
    try {
      const perms = await this.workspace.backend.myPermissions(this.journalId);
      if (!this.#isClosed()) this.#permGate.take(perms, permSeq);
    } catch {
      if (!this.#isClosed()) {
        this.#permGate.take(
          permissionsOfRole(fallbackRole, {
            isGuest: this.workspace.info?.role === 'guest',
            isWorkspaceAdmin: this.workspace.info?.role === 'admin',
          }),
          permSeq,
        );
      }
    }
  }

  async load(initialEntryId?: string): Promise<void> {
    if (this.#isClosed()) return;
    const seq = ++this.#loadSeq;
    this.status = 'loading';
    this.missing = false;
    this.#watch();
    try {
      const backend = this.workspace.backend;
      const permSeq = this.#permGate.nextSeq();
      const [journal, members, permissions] = await Promise.all([
        containerOfWorkspace(backend, this.journalId, this.workspace.info?.id, 'journal'),
        backend.members(this.journalId),
        backend.myPermissions(this.journalId),
      ]);
      if (this.#isClosed() || seq !== this.#loadSeq) return;
      this.journal = journal;
      this.workspace.receiveContainer(journal);
      this.members = members;
      this.#permGate.take(permissions, permSeq);
      void this.workspace.learnUsers(members.map((m) => m.userId));
      this.status = 'ready';
      if (initialEntryId) this.showEntry(initialEntryId);
      await this.reloadEntries();
    } catch (error) {
      if (this.#isClosed() || seq !== this.#loadSeq) return;
      if (isBackendError(error) && (error.status === 404 || error.status === 403)) {
        this.missing = true;
        this.status = 'ready';
        return;
      }
      this.workspace.report('load', error);
      this.status = 'failed';
    }
  }

  #entriesQuery(cursor?: { beforeRecordedAt: number; beforeId: string }) {
    const bounds = monthBounds(this.monthFilter);
    return {
      limit: JOURNAL_PAGE_LIMIT,
      ...(cursor ?? {}),
      ...(this.tagFilter ? { tag: this.tagFilter } : {}),
      ...(bounds ?? {}),
    };
  }

  async reloadEntries(): Promise<void> {
    if (this.#isClosed()) return;
    const seq = ++this.#entriesSeq;
    this.entriesStatus = 'loading';
    try {
      const api = await this.api();
      const [page, tags] = await Promise.all([
        api.listEntries(this.journalId, this.#entriesQuery()),
        api.listTags(this.journalId),
      ]);
      if (this.#isClosed() || seq !== this.#entriesSeq) return;
      this.entries = [...page.entries];
      this.hasMore = page.hasMore;
      this.#nextBeforeRecordedAt = page.nextBeforeRecordedAt;
      this.#nextBeforeId = page.nextBeforeId;
      this.tags = tags;
      this.entriesStatus = 'ready';
      const people = page.entries.flatMap((e) => [e.createdBy, e.modifiedBy]).filter(Boolean);
      if (people.length > 0) void this.workspace.learnUsers(people);
    } catch (error) {
      if (this.#isClosed() || seq !== this.#entriesSeq) return;
      this.workspace.report('load', error);
      this.entriesStatus = 'failed';
    }
  }

  async loadMore(): Promise<void> {
    if (this.#isClosed() || !this.hasMore || this.loadingMore) return;
    const beforeRecordedAt = this.#nextBeforeRecordedAt;
    const beforeId = this.#nextBeforeId;
    if (beforeRecordedAt === undefined || !beforeId) return;
    const seq = this.#entriesSeq;
    this.loadingMore = true;
    try {
      const api = await this.api();
      const page = await api.listEntries(
        this.journalId,
        this.#entriesQuery({ beforeRecordedAt, beforeId }),
      );
      if (this.#isClosed() || seq !== this.#entriesSeq) return;
      const added = page.entries.filter((e) => !this.entries.some((seen) => seen.id === e.id));
      this.entries = [...this.entries, ...added];
      this.hasMore = page.hasMore;
      this.#nextBeforeRecordedAt = page.nextBeforeRecordedAt;
      this.#nextBeforeId = page.nextBeforeId;
    } catch (error) {
      if (!this.#isClosed()) this.workspace.report('load', error);
    } finally {
      this.loadingMore = false;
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
    this.tagFilter = undefined;
    this.monthFilter = '';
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
    const prev = this.entries.find((e) => e.id === detail.id);
    const summary = summaryFromJournalDetail(detail, prev);
    const next = [...this.entries.filter((e) => e.id !== detail.id), summary].sort(
      compareJournalSummary,
    );
    this.entries = next;
    if (this.openEntry?.entryId === detail.id) this.openEntry.applyDetail(detail);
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
      this.joining = false;
      this.#awaitingJoin = false;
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
    try {
      const api = await this.api();
      const tags = await api.listTags(this.journalId);
      if (!this.#closed) this.tags = tags;
    } catch (error) {
      if (!this.#closed) this.workspace.report('load', error);
    }
  }

  #watch(): void {
    if (this.#unlisten) return;
    this.#unlisten = this.workspace.backend.watchContainer(this.journalId, (change: Change) => {
      if (this.#closed) return;
      if (change.kind === 'container') {
        this.journal = change.container;
        this.workspace.receiveContainer(change.container);
      } else if (change.kind === 'containerDeleted') {
        this.missing = true;
      } else if (change.kind === 'journalEntries') {
        if (change.entryIds.length > 0) {
          void this.reloadEntries();
          const activeId = this.openEntry?.entryId;
          if (activeId && change.entryIds.includes(activeId)) {
            void this.openEntry?.refresh();
          }
        }
      } else if (change.kind === 'blocksDeleted') {
        const gone = change.blockIds;
        this.entries = this.entries.filter((e) => !gone.includes(e.id));
        if (this.openEntry && gone.includes(this.openEntry.entryId)) {
          this.openEntry.markRemoved('others');
        }
      } else if (change.kind === 'members') {
        this.members = change.members;
      } else if (change.kind === 'resync') {
        void this.load(this.openEntry?.entryId);
      }
    });
  }

  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#unlisten?.();
    this.#unlisten = undefined;
    this.openEntry?.close();
    this.openEntry = undefined;
  }
}
