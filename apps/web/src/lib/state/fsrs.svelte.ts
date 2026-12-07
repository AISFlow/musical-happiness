/**
 * Reactive workspace store for personal FSRS spaced-repetition flashcards.
 * Dynamically imports the backend's lazy FSRS client on first use and guards
 * every async load with a monotonic generation counter so stale responses
 * never overwrite newer workspace or filter state.
 */
import { SvelteSet } from 'svelte/reactivity';

import type { DownloadedFile } from './backend-model.ts';
import type {
  AnkiImportResult,
  CreateFsrsCardRequest,
  ExportAnkiTsvOptions,
  FsrsApi,
  FsrsCardView,
  FsrsRating,
  FsrsSourceJump,
  ImportAnkiTsvRequest,
  ListFsrsCardsQuery,
  PatchFsrsCardRequest,
  ReviewedFsrsCard,
} from './fsrs-types.ts';
import { isBackendError } from './problems.ts';
import type { Workspace } from './workspace.svelte.ts';

export class FsrsStore {
  cards = $state.raw<FsrsCardView[]>([]);
  dueCount = $state(0);
  totalCount = $state(0);
  canUseFsrs = $state(true);
  status = $state<'idle' | 'loading' | 'ready' | 'failed'>('idle');
  readonly busyIds = new SvelteSet<string>();
  mutating = $state(false);
  /** Set when a mutation returns 403 `plan_limit`, keeping read/export active. */
  planBlocked = $state(false);

  readonly #workspace: Workspace;
  #generation = 0;
  #abort: AbortController | undefined;
  #lastQuery: { workspaceId: string; query: ListFsrsCardsQuery } | undefined;

  constructor(workspace: Workspace) {
    this.#workspace = workspace;
  }

  async #api(): Promise<FsrsApi | undefined> {
    const loader = this.#workspace.backend.fsrs;
    return loader ? loader() : undefined;
  }

  #setBusy(id: string, active: boolean): void {
    if (active) this.busyIds.add(id);
    else this.busyIds.delete(id);
  }

  #notePlanLimit(error: unknown): boolean {
    if (isBackendError(error) && error.status === 403 && error.reason === 'plan_limit') {
      this.canUseFsrs = false;
      this.planBlocked = true;
      return true;
    }
    return false;
  }

  async load(workspaceId: string, query: ListFsrsCardsQuery = {}): Promise<void> {
    this.#abort?.abort();
    const controller = new AbortController();
    this.#abort = controller;
    const gen = ++this.#generation;
    this.#lastQuery = { workspaceId, query };
    this.status = 'loading';
    try {
      const api = await this.#api();
      if (!api) {
        if (gen === this.#generation) this.status = 'idle';
        return;
      }
      if (gen !== this.#generation) return;
      const listed = await api.listCards(workspaceId, query, controller.signal);
      if (gen !== this.#generation) return;
      this.cards = listed.cards;
      this.dueCount = listed.dueCount;
      this.totalCount = listed.totalCount;
      this.canUseFsrs = listed.canUseFsrs;
      this.planBlocked = !listed.canUseFsrs;
      this.status = 'ready';
    } catch (error) {
      if (controller.signal.aborted || gen !== this.#generation) return;
      this.status = 'failed';
      this.#workspace.report('load', error);
    } finally {
      if (this.#abort === controller) this.#abort = undefined;
    }
  }

  async reload(): Promise<void> {
    if (!this.#lastQuery) return;
    await this.load(this.#lastQuery.workspaceId, this.#lastQuery.query);
  }

  #supersedeInFlightLoad(): boolean {
    const active = this.#abort !== undefined;
    this.#generation += 1;
    this.#abort?.abort();
    this.#abort = undefined;
    return active;
  }

  #finishMutation(superseded: boolean): void {
    if (superseded && this.#lastQuery) {
      void this.reload();
    } else if (this.status === 'loading') {
      this.status = this.cards.length > 0 ? 'ready' : 'idle';
    }
  }

  async create(
    workspaceId: string,
    request: CreateFsrsCardRequest,
  ): Promise<FsrsCardView | undefined> {
    const superseded = this.#supersedeInFlightLoad();
    this.mutating = true;
    try {
      const api = await this.#api();
      if (!api) return undefined;
      const created = await api.createCard(workspaceId, request);
      this.totalCount += 1;
      if (created.dueAt <= Date.now()) this.dueCount += 1;
      this.cards = [created, ...this.cards];
      if (this.status === 'loading') this.status = 'ready';
      return created;
    } catch (error) {
      if (!this.#notePlanLimit(error)) this.#workspace.report('save', error);
      return undefined;
    } finally {
      this.mutating = false;
      this.#finishMutation(superseded);
    }
  }

  async patch(
    workspaceId: string,
    cardId: string,
    request: PatchFsrsCardRequest,
  ): Promise<FsrsCardView | undefined> {
    const superseded = this.#supersedeInFlightLoad();
    this.#setBusy(cardId, true);
    try {
      const api = await this.#api();
      if (!api) return undefined;
      const updated = await api.patchCard(workspaceId, cardId, request);
      this.cards = this.cards.map((card) => (card.id === cardId ? updated : card));
      if (this.status === 'loading') this.status = 'ready';
      return updated;
    } catch (error) {
      if (!this.#notePlanLimit(error)) this.#workspace.report('save', error);
      return undefined;
    } finally {
      this.#setBusy(cardId, false);
      this.#finishMutation(superseded);
    }
  }

  async remove(workspaceId: string, cardId: string): Promise<boolean> {
    const superseded = this.#supersedeInFlightLoad();
    this.#setBusy(cardId, true);
    try {
      const api = await this.#api();
      if (!api) return false;
      const existing = this.cards.find((card) => card.id === cardId);
      await api.deleteCard(workspaceId, cardId);
      this.cards = this.cards.filter((card) => card.id !== cardId);
      this.totalCount = Math.max(0, this.totalCount - 1);
      if (existing && existing.dueAt <= Date.now()) {
        this.dueCount = Math.max(0, this.dueCount - 1);
      }
      if (this.status === 'loading') this.status = 'ready';
      return true;
    } catch (error) {
      this.#workspace.report('save', error);
      return false;
    } finally {
      this.#setBusy(cardId, false);
      this.#finishMutation(superseded);
    }
  }

  async review(
    workspaceId: string,
    cardId: string,
    rating: FsrsRating,
  ): Promise<ReviewedFsrsCard | undefined> {
    const superseded = this.#supersedeInFlightLoad();
    this.#setBusy(cardId, true);
    try {
      const api = await this.#api();
      if (!api) return undefined;
      const wasDue =
        (this.cards.find((card) => card.id === cardId)?.dueAt ?? Infinity) <= Date.now();
      const reviewed = await api.reviewCard(workspaceId, cardId, rating);
      const stillDue = reviewed.card.dueAt <= Date.now();
      if (wasDue && !stillDue) this.dueCount = Math.max(0, this.dueCount - 1);
      else if (!wasDue && stillDue) this.dueCount += 1;
      if (this.#lastQuery?.query.dueOnly && !stillDue) {
        this.cards = this.cards.filter((card) => card.id !== cardId);
      } else {
        this.cards = this.cards.map((card) => (card.id === cardId ? reviewed.card : card));
      }
      if (this.status === 'loading') this.status = 'ready';
      return reviewed;
    } catch (error) {
      if (!this.#notePlanLimit(error)) this.#workspace.report('save', error);
      return undefined;
    } finally {
      this.#setBusy(cardId, false);
      this.#finishMutation(superseded);
    }
  }

  async resolveSource(workspaceId: string, cardId: string): Promise<FsrsSourceJump | undefined> {
    try {
      const api = await this.#api();
      if (!api) return undefined;
      return await api.resolveSource(workspaceId, cardId);
    } catch (error) {
      this.#workspace.report('load', error);
      return undefined;
    }
  }

  async importTsv(
    workspaceId: string,
    request: ImportAnkiTsvRequest,
  ): Promise<AnkiImportResult | undefined> {
    this.mutating = true;
    try {
      const api = await this.#api();
      if (!api) return undefined;
      const result = await api.importTsv(workspaceId, request);
      if (result.importedCount > 0) await this.reload();
      return result;
    } catch (error) {
      if (!this.#notePlanLimit(error)) this.#workspace.report('save', error);
      return undefined;
    } finally {
      this.mutating = false;
    }
  }

  async exportTsv(
    workspaceId: string,
    options?: ExportAnkiTsvOptions,
  ): Promise<DownloadedFile | undefined> {
    this.mutating = true;
    try {
      const api = await this.#api();
      if (!api) return undefined;
      return await api.exportTsv(workspaceId, options);
    } catch (error) {
      this.#workspace.report('load', error);
      return undefined;
    } finally {
      this.mutating = false;
    }
  }

  close(): void {
    this.#generation += 1;
    this.#abort?.abort();
    this.#abort = undefined;
    this.#lastQuery = undefined;
  }
}
