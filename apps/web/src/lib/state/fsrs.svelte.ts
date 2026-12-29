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

function sameScope(
  prev: { workspaceId: string; query: ListFsrsCardsQuery } | undefined,
  workspaceId: string,
  query: ListFsrsCardsQuery,
): boolean {
  if (prev?.workspaceId !== workspaceId) return false;
  const a = prev.query;
  return (
    Boolean(a.dueOnly) === Boolean(query.dueOnly) &&
    a.deckContainerId === query.deckContainerId &&
    a.sourceKind === query.sourceKind &&
    a.sourceTargetId === query.sourceTargetId &&
    a.tag === query.tag &&
    a.limit === query.limit
  );
}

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
  #workspaceGen = 0;
  #queryGen = 0;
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

  #matchesWorkspace(wsGen: number, workspaceId: string): boolean {
    return (
      wsGen === this.#workspaceGen &&
      (this.#lastQuery === undefined || this.#lastQuery.workspaceId === workspaceId)
    );
  }

  #matchesQuery(wsGen: number, queryGen: number, workspaceId: string): boolean {
    return this.#matchesWorkspace(wsGen, workspaceId) && queryGen === this.#queryGen;
  }

  async load(workspaceId: string, query: ListFsrsCardsQuery = {}): Promise<void> {
    this.#abort?.abort();
    const controller = new AbortController();
    this.#abort = controller;
    if (this.#lastQuery !== undefined && this.#lastQuery.workspaceId !== workspaceId) {
      this.#workspaceGen += 1;
      this.busyIds.clear();
      this.mutating = false;
    }
    if (!sameScope(this.#lastQuery, workspaceId, query)) this.#queryGen += 1;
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

  #finishMutation(
    superseded: boolean,
    committed: boolean,
    wsGen: number,
    queryGen: number,
    workspaceId: string,
  ): void {
    if (!this.#matchesWorkspace(wsGen, workspaceId)) return;
    const sameQuery = queryGen === this.#queryGen;
    if (this.#lastQuery && ((superseded && sameQuery) || (committed && !sameQuery))) {
      void this.reload();
    } else if (this.status === 'loading' && sameQuery) {
      this.status = this.cards.length > 0 ? 'ready' : 'idle';
    }
  }

  async create(
    workspaceId: string,
    request: CreateFsrsCardRequest,
  ): Promise<FsrsCardView | undefined> {
    const [wsGen, queryGen] = [this.#workspaceGen, this.#queryGen];
    const superseded = this.#supersedeInFlightLoad();
    let committed = false;
    this.mutating = true;
    try {
      const api = await this.#api();
      if (!api || !this.#matchesWorkspace(wsGen, workspaceId)) return undefined;
      const created = await api.createCard(workspaceId, request);
      if (!this.#matchesWorkspace(wsGen, workspaceId)) return undefined;
      committed = true;
      if (queryGen === this.#queryGen) {
        this.totalCount += 1;
        const isDue = created.dueAt <= Date.now();
        if (isDue) this.dueCount += 1;
        if (!this.#lastQuery?.query.dueOnly || isDue) {
          this.cards = [created, ...this.cards];
        }
        if (this.status === 'loading') this.status = 'ready';
      }
      return created;
    } catch (error) {
      if (this.#matchesWorkspace(wsGen, workspaceId) && !this.#notePlanLimit(error)) {
        this.#workspace.report('save', error);
      }
      return undefined;
    } finally {
      if (this.#matchesWorkspace(wsGen, workspaceId)) this.mutating = false;
      this.#finishMutation(superseded, committed, wsGen, queryGen, workspaceId);
    }
  }

  async patch(
    workspaceId: string,
    cardId: string,
    request: PatchFsrsCardRequest,
  ): Promise<FsrsCardView | undefined> {
    const [wsGen, queryGen] = [this.#workspaceGen, this.#queryGen];
    let superseded = this.#supersedeInFlightLoad();
    let committed = false;
    this.#setBusy(cardId, true);
    try {
      const api = await this.#api();
      if (!api || !this.#matchesWorkspace(wsGen, workspaceId)) return undefined;
      const updated = await api.patchCard(workspaceId, cardId, request);
      if (!this.#matchesWorkspace(wsGen, workspaceId)) return undefined;
      committed = true;
      // A list asked for since may have been read before the change was: it is read again.
      if (this.#supersedeInFlightLoad()) superseded = true;
      this.cards = this.cards.map((card) => (card.id === cardId ? updated : card));
      if (queryGen === this.#queryGen && this.status === 'loading') this.status = 'ready';
      return updated;
    } catch (error) {
      if (this.#matchesWorkspace(wsGen, workspaceId) && !this.#notePlanLimit(error)) {
        this.#workspace.report('save', error);
      }
      return undefined;
    } finally {
      if (this.#matchesWorkspace(wsGen, workspaceId)) this.#setBusy(cardId, false);
      this.#finishMutation(superseded, committed, wsGen, queryGen, workspaceId);
    }
  }

  async remove(workspaceId: string, cardId: string): Promise<boolean> {
    const [wsGen, queryGen] = [this.#workspaceGen, this.#queryGen];
    const superseded = this.#supersedeInFlightLoad();
    let committed = false;
    this.#setBusy(cardId, true);
    try {
      const api = await this.#api();
      if (!api || !this.#matchesWorkspace(wsGen, workspaceId)) return false;
      const existing = this.cards.find((card) => card.id === cardId);
      await api.deleteCard(workspaceId, cardId);
      if (!this.#matchesWorkspace(wsGen, workspaceId)) return false;
      committed = true;
      this.cards = this.cards.filter((card) => card.id !== cardId);
      if (queryGen === this.#queryGen) {
        this.totalCount = Math.max(0, this.totalCount - 1);
        if (existing && existing.dueAt <= Date.now()) {
          this.dueCount = Math.max(0, this.dueCount - 1);
        }
        if (this.status === 'loading') this.status = 'ready';
      }
      return true;
    } catch (error) {
      if (this.#matchesWorkspace(wsGen, workspaceId)) this.#workspace.report('save', error);
      return false;
    } finally {
      if (this.#matchesWorkspace(wsGen, workspaceId)) this.#setBusy(cardId, false);
      this.#finishMutation(superseded, committed, wsGen, queryGen, workspaceId);
    }
  }

  async review(
    workspaceId: string,
    cardId: string,
    rating: FsrsRating,
  ): Promise<ReviewedFsrsCard | undefined> {
    const [wsGen, queryGen] = [this.#workspaceGen, this.#queryGen];
    const superseded = this.#supersedeInFlightLoad();
    let committed = false;
    this.#setBusy(cardId, true);
    try {
      const api = await this.#api();
      if (!api || !this.#matchesWorkspace(wsGen, workspaceId)) return undefined;
      const wasDue =
        (this.cards.find((card) => card.id === cardId)?.dueAt ?? Infinity) <= Date.now();
      const reviewed = await api.reviewCard(workspaceId, cardId, rating);
      if (!this.#matchesWorkspace(wsGen, workspaceId)) return undefined;
      committed = true;
      const stillDue = reviewed.card.dueAt <= Date.now();
      if (this.#lastQuery?.query.dueOnly && !stillDue) {
        this.cards = this.cards.filter((card) => card.id !== cardId);
      } else {
        this.cards = this.cards.map((card) => (card.id === cardId ? reviewed.card : card));
      }
      if (queryGen === this.#queryGen) {
        if (wasDue && !stillDue) this.dueCount = Math.max(0, this.dueCount - 1);
        else if (!wasDue && stillDue) this.dueCount += 1;
        if (this.status === 'loading') this.status = 'ready';
      }
      return reviewed;
    } catch (error) {
      if (this.#matchesWorkspace(wsGen, workspaceId) && !this.#notePlanLimit(error)) {
        this.#workspace.report('save', error);
      }
      return undefined;
    } finally {
      if (this.#matchesWorkspace(wsGen, workspaceId)) this.#setBusy(cardId, false);
      this.#finishMutation(superseded, committed, wsGen, queryGen, workspaceId);
    }
  }

  async resolveSource(
    workspaceId: string,
    cardId: string,
    signal?: AbortSignal,
  ): Promise<FsrsSourceJump | undefined> {
    const [wsGen, queryGen] = [this.#workspaceGen, this.#queryGen];
    try {
      const api = await this.#api();
      if (!api || signal?.aborted || !this.#matchesQuery(wsGen, queryGen, workspaceId)) {
        return undefined;
      }
      const jump = await api.resolveSource(workspaceId, cardId, signal);
      if (signal?.aborted || !this.#matchesQuery(wsGen, queryGen, workspaceId)) return undefined;
      return jump;
    } catch (error) {
      if (!signal?.aborted && this.#matchesQuery(wsGen, queryGen, workspaceId)) {
        this.#workspace.report('load', error);
      }
      return undefined;
    }
  }

  async importTsv(
    workspaceId: string,
    request: ImportAnkiTsvRequest,
  ): Promise<AnkiImportResult | undefined> {
    const wsGen = this.#workspaceGen;
    this.mutating = true;
    try {
      const api = await this.#api();
      if (!api || !this.#matchesWorkspace(wsGen, workspaceId)) return undefined;
      const result = await api.importTsv(workspaceId, request);
      if (!this.#matchesWorkspace(wsGen, workspaceId)) return undefined;
      if (result.importedCount > 0) await this.reload();
      return result;
    } catch (error) {
      if (this.#matchesWorkspace(wsGen, workspaceId) && !this.#notePlanLimit(error)) {
        this.#workspace.report('save', error);
      }
      return undefined;
    } finally {
      if (this.#matchesWorkspace(wsGen, workspaceId)) this.mutating = false;
    }
  }

  async exportTsv(
    workspaceId: string,
    options?: ExportAnkiTsvOptions,
  ): Promise<DownloadedFile | undefined> {
    const wsGen = this.#workspaceGen;
    this.mutating = true;
    try {
      const api = await this.#api();
      if (!api || !this.#matchesWorkspace(wsGen, workspaceId)) return undefined;
      return await api.exportTsv(workspaceId, options);
    } catch (error) {
      if (this.#matchesWorkspace(wsGen, workspaceId)) this.#workspace.report('load', error);
      return undefined;
    } finally {
      if (this.#matchesWorkspace(wsGen, workspaceId)) this.mutating = false;
    }
  }

  close(): void {
    this.#workspaceGen += 1;
    this.#queryGen += 1;
    this.#generation += 1;
    this.#abort?.abort();
    this.#abort = undefined;
    this.#lastQuery = undefined;
    this.busyIds.clear();
    this.mutating = false;
  }
}
