/**
 * One open entry of a journal (`JournalStore.openEntry`): loads the full
 * `JournalEntryDetail`, coordinates its collaborative Yjs room
 * (`CollaborativeBodyState`) and inline uploads (`BodyUploads`), and exposes
 * the exact `CardBody` surface so rich-text editing, `[[references]]`,
 * attachments, and revision history work identically to wiki pages.
 */
import { sameDocNode } from '../editor/same-doc.ts';
import type { DocNode } from '../editor/schema.ts';

import {
  isBackendError,
  type BodyDocState,
  type JournalEntryDetail,
  type JournalEntrySummary,
  type Journals,
} from './backend.ts';
import { BodyUploads } from './body-uploads.svelte.ts';
import { CollaborativeBodyState } from './collab-body.svelte.ts';
import type { TransferOptions } from './transfers.svelte.ts';
import { mentionedIn } from './user-names.ts';
import type { LoadStatus, Workspace } from './workspace.svelte.ts';

export interface JournalEntryHost {
  readonly workspace: Workspace;
  readonly journalId: string;
  readonly containerWorkspaceId: string | undefined;
  readonly canEdit: boolean;
  api(): Promise<Journals>;
  writeJoined<T>(write: () => Promise<T>): Promise<T>;
  receiveEntryDetail(detail: JournalEntryDetail): void;
}

export class JournalEntryStore {
  readonly host: JournalEntryHost;
  readonly entryId: string;

  status = $state<LoadStatus>('idle');
  missing = $state(false);
  removed = $state.raw<{ by: 'others' | 'reader'; title: string } | undefined>(undefined);
  detail = $state.raw<JournalEntryDetail | undefined>(undefined);
  body = $state.raw<DocNode | null>(null);

  readonly #collab: CollaborativeBodyState;
  readonly #uploads: BodyUploads;
  #closed = false;
  #readings = 0;

  constructor(host: JournalEntryHost, entryId: string, initial?: JournalEntrySummary) {
    this.host = host;
    this.entryId = entryId;
    if (initial) {
      this.detail = {
        id: initial.id,
        journalId: initial.journalId,
        title: initial.title,
        recordedAt: initial.recordedAt,
        tags: initial.tags,
        body: null,
        createdBy: initial.createdBy,
        modifiedBy: initial.modifiedBy,
        createdAt: initial.createdAt,
        updatedAt: initial.updatedAt,
      };
    }
    this.#uploads = new BodyUploads(() => this.host.workspace);
    this.#collab = new CollaborativeBodyState({
      workspace: host.workspace,
      probeStillThere: () => this.#read(),
      onGone: () => {
        this.markRemoved('others');
      },
      onDocReleased: () => {
        void this.refresh();
      },
    });
  }

  get room(): BodyDocState | undefined {
    return this.#collab.room;
  }

  get lost(): readonly string[] {
    return this.#collab.lost;
  }

  get isClosed(): boolean {
    return this.#closed;
  }

  #isClosed(): boolean {
    return this.#closed;
  }

  async #read(): Promise<JournalEntryDetail> {
    const api = await this.host.api();
    return api.getEntry(this.host.journalId, this.entryId);
  }

  async load(): Promise<void> {
    if (this.#isClosed()) return;
    const seq = ++this.#readings;
    this.status = 'loading';
    this.missing = false;
    try {
      const read = await this.#read();
      if (this.#isClosed() || seq !== this.#readings) return;
      this.applyDetail(read);
      this.status = 'ready';
    } catch (error) {
      if (this.#isClosed() || seq !== this.#readings) return;
      if (isBackendError(error) && (error.status === 404 || error.status === 403)) {
        this.missing = true;
        this.status = 'ready';
        return;
      }
      this.host.workspace.report('load', error);
      this.status = 'failed';
    }
  }

  async refresh(): Promise<void> {
    if (this.#isClosed()) return;
    const seq = ++this.#readings;
    try {
      const read = await this.#read();
      if (this.#isClosed() || seq !== this.#readings) return;
      this.applyDetail(read);
      if (this.status !== 'ready') this.status = 'ready';
    } catch (error) {
      if (this.#isClosed() || seq !== this.#readings) return;
      if (isBackendError(error) && (error.status === 404 || error.status === 403)) {
        this.markRemoved('others');
      }
    }
  }

  applyDetail(next: JournalEntryDetail): void {
    this.detail = next;
    if (!sameDocNode(this.body, next.body)) this.body = next.body;
    const people = [next.createdBy, next.modifiedBy, ...mentionedIn(next.body)].filter(Boolean);
    if (people.length > 0) void this.host.workspace.learnUsers(people);
  }

  applyRestored(next: JournalEntryDetail): void {
    if (this.#closed) return;
    this.applyDetail(next);
    this.host.receiveEntryDetail(next);
  }

  markRemoved(by: 'others' | 'reader'): void {
    if (this.removed) return;
    this.removed = { by, title: this.detail?.title ?? '' };
    this.#collab.close();
  }

  openBody(): void {
    if (this.#closed || this.removed) return;
    const wsId = this.host.containerWorkspaceId ?? this.host.workspace.info?.id;
    this.#collab.open(this.host.workspace.backend, wsId, this.host.journalId, this.entryId);
  }

  /** Runs `flush` just before the body's room is left or settled (`CollaborativeBodyState.beforeClose`). */
  beforeBodyCloses(flush: () => void, hasDraft?: () => boolean): () => void {
    return this.#collab.beforeClose(flush, hasDraft);
  }

  closeBody(): void {
    this.#collab.close();
  }

  retryBody(): void {
    if (this.#closed || this.removed) return;
    this.#collab.retry();
  }

  settleBody(): Promise<void> {
    return this.#collab.settle();
  }

  sayLost(note: string): void {
    this.#collab.sayLost(note);
  }

  dismissLost(): void {
    this.#collab.dismissLost();
  }

  uploadFile(file: File): Promise<string> {
    return this.#uploads.run(file, (options: TransferOptions) =>
      this.host.writeJoined(() =>
        this.host.workspace.backend.upload(this.host.journalId, file, options),
      ),
    );
  }

  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#collab.close();
    this.#uploads.giveUp();
  }
}
