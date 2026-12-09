/**
 * The goals of one workspace as its screen has them (`GoalsPage`): the list the period
 * and status pills ask for, the goal selected with its history and check-ins, and the
 * writes that change them. Goals have no live events: every read is guarded by its own
 * generation and aborted by the next, so that a late answer never replaces a newer one,
 * and a key result's slider sends one value at a time, the latest last.
 */
import type {
  CreateGoalCheckinRequest,
  CreateGoalRequest,
  CreateKeyResultRequest,
  GoalCheckin,
  GoalDetail,
  GoalList,
  GoalsApi,
  GoalView,
  KeyResultView,
  ListGoalsQuery,
  PatchGoalRequest,
  PatchKeyResultRequest,
} from './goal-types.ts';
import type { Workspace } from './workspace.svelte.ts';

/** One read that the next of its kind supersedes. */
class Latest {
  #generation = 0;
  #abort: AbortController | undefined;

  /** A new read: the one before it is aborted, and its answer will be dropped. */
  begin(): { signal: AbortSignal; current: () => boolean } {
    this.#abort?.abort();
    const controller = new AbortController();
    this.#abort = controller;
    const generation = ++this.#generation;
    return {
      signal: controller.signal,
      current: () => generation === this.#generation && !controller.signal.aborted,
    };
  }

  stop(): void {
    this.#generation += 1;
    this.#abort?.abort();
    this.#abort = undefined;
  }
}

export class GoalsStore {
  list = $state.raw<GoalList | undefined>(undefined);
  /** Unfiltered workspace goals (active and archived) for parent/child titles and parent select. */
  catalog = $state.raw<readonly GoalView[]>([]);
  /** Goals matching the active period/search/archive scope across every status, for status pill counts. */
  statusPool = $state.raw<readonly GoalView[]>([]);
  status = $state<'loading' | 'ready' | 'failed'>('loading');
  query = $state.raw<ListGoalsQuery>({});
  /** The query of the last list read that came back, which a failed read returns to. */
  #shownQuery: ListGoalsQuery = {};
  selectedId = $state<string | undefined>(undefined);
  detail = $state.raw<GoalDetail | undefined>(undefined);
  checkins = $state.raw<GoalCheckin[]>([]);
  nextCursor = $state<string | null>(null);
  /** How many writes are on their way. */
  #writes = $state(0);
  /** Whether a write is on its way, which the forms wait for. */
  readonly saving = $derived(this.#writes > 0);

  readonly workspaceId: string;
  readonly #workspace: Workspace;
  readonly #listRead = new Latest();
  readonly #detailRead = new Latest();
  readonly #pageRead = new Latest();
  /** The value each key result's slider last asked for, not yet sent. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #pendingValues = new Map<string, number>();
  /** The key results whose values are on their way. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #sendingValues = new Set<string>();
  #catalogLoaded = false;
  #closed = false;

  constructor(workspace: Workspace, workspaceId: string) {
    this.#workspace = workspace;
    this.workspaceId = workspaceId;
  }

  async #api(): Promise<GoalsApi | undefined> {
    const loader = this.#workspace.backend.goals;
    return loader ? loader() : undefined;
  }

  #learnGoalUsers(views: readonly GoalView[]): void {
    const people = views.flatMap((view) => [
      view.goal.ownerUserId,
      view.goal.createdBy,
      ...(view.latestCheckin ? [view.latestCheckin.authorId] : []),
    ]);
    if (people.length > 0) void this.#workspace.learnUsers(people);
  }

  /** Reads the list anew, with `query` when it is given. */
  async load(
    query: ListGoalsQuery = this.query,
    includeCatalog = !this.#catalogLoaded,
  ): Promise<void> {
    this.query = query;
    const read = this.#listRead.begin();
    const needsPool = query.status !== undefined;
    const isFullCatalog =
      !query.period && !query.status && !query.q && query.includeArchived === true;
    try {
      const api = await this.#api();
      if (!api || !read.current()) return;
      const [list, poolList, catalogList] = await Promise.all([
        api.list(this.workspaceId, query, read.signal),
        needsPool
          ? api.list(this.workspaceId, { ...query, status: undefined }, read.signal)
          : Promise.resolve(undefined),
        includeCatalog && !isFullCatalog
          ? api.list(this.workspaceId, { includeArchived: true }, read.signal)
          : Promise.resolve(undefined),
      ]);
      if (!read.current()) return;
      this.#shownQuery = query;
      this.list = list;
      this.statusPool = poolList ? poolList.goals : list.goals;
      if (isFullCatalog) {
        this.catalog = list.goals;
        this.#catalogLoaded = true;
      } else if (catalogList) {
        this.catalog = catalogList.goals;
        this.#catalogLoaded = true;
      }
      this.status = 'ready';
      this.#learnGoalUsers(catalogList ? catalogList.goals : list.goals);
    } catch (error) {
      if (!read.current()) return;
      // Kept, a query the server refuses would be asked again by every read after a write.
      this.query = this.#shownQuery;
      this.status = 'failed';
      this.#workspace.report('load', error);
    }
  }

  /** Selects the goal `goalId` and reads it, with its first page of check-ins. */
  async select(goalId: string | undefined): Promise<void> {
    if (goalId !== this.selectedId) {
      this.selectedId = goalId;
      this.detail = undefined;
      this.checkins = [];
      this.nextCursor = null;
    }
    if (goalId === undefined) {
      this.#detailRead.stop();
      this.#pageRead.stop();
      return;
    }
    await Promise.all([this.#readDetail(goalId), this.#readPage(goalId, undefined)]);
  }

  async #readDetail(goalId: string): Promise<void> {
    const read = this.#detailRead.begin();
    try {
      const api = await this.#api();
      if (!api || !read.current()) return;
      const detail = await api.get(this.workspaceId, goalId, read.signal);
      if (!read.current() || this.selectedId !== goalId) return;
      this.detail = detail;
      this.#learnGoalUsers([detail.view]);
    } catch (error) {
      if (read.current()) this.#workspace.report('load', error);
    }
  }

  async #readPage(goalId: string, cursor: string | undefined): Promise<void> {
    const read = this.#pageRead.begin();
    try {
      const api = await this.#api();
      if (!api || !read.current()) return;
      const page = await api.checkins(this.workspaceId, goalId, cursor, read.signal);
      if (!read.current() || this.selectedId !== goalId) return;
      this.checkins = cursor === undefined ? page.checkins : [...this.checkins, ...page.checkins];
      this.nextCursor = page.nextCursor;
      const authors = page.checkins.map((checkin) => checkin.authorId);
      if (authors.length > 0) void this.#workspace.learnUsers(authors);
    } catch (error) {
      if (read.current()) this.#workspace.report('load', error);
    }
  }

  /** The next page of the selected goal's check-ins. */
  async more(): Promise<void> {
    const goalId = this.selectedId;
    if (goalId === undefined || this.nextCursor === null) return;
    await this.#readPage(goalId, this.nextCursor);
  }

  /** The list, and the goal selected, read again after a write. */
  async refresh(): Promise<void> {
    if (this.#closed) return;
    const goalId = this.selectedId;
    await Promise.all([
      this.load(this.query, true),
      goalId === undefined ? undefined : this.#readDetail(goalId),
      goalId === undefined ? undefined : this.#readPage(goalId, undefined),
    ]);
  }

  /** Runs `write` against the API, then reads anew on success; rethrows for the form to show. */
  async #write<T>(
    write: (api: GoalsApi) => Promise<T>,
    afterSuccess?: () => void,
  ): Promise<T | undefined> {
    this.#writes += 1;
    try {
      const api = await this.#api();
      if (!api) return undefined;
      const result = await write(api);
      afterSuccess?.();
      void this.refresh();
      return result;
    } finally {
      this.#writes -= 1;
    }
  }

  create(request: CreateGoalRequest): Promise<GoalView | undefined> {
    return this.#write((api) => api.create(this.workspaceId, request));
  }

  patch(goalId: string, request: PatchGoalRequest): Promise<GoalView | undefined> {
    return this.#write((api) => api.patch(this.workspaceId, goalId, request));
  }

  async remove(goalId: string): Promise<void> {
    await this.#write(
      (api) => api.remove(this.workspaceId, goalId),
      () => {
        if (this.selectedId === goalId) {
          this.selectedId = undefined;
          this.detail = undefined;
          this.checkins = [];
          this.nextCursor = null;
          this.#detailRead.stop();
          this.#pageRead.stop();
        }
      },
    );
  }

  addKeyResult(
    goalId: string,
    request: CreateKeyResultRequest,
  ): Promise<KeyResultView | undefined> {
    return this.#write((api) => api.createKeyResult(this.workspaceId, goalId, request));
  }

  patchKeyResult(
    goalId: string,
    keyResultId: string,
    request: PatchKeyResultRequest,
  ): Promise<KeyResultView | undefined> {
    return this.#write((api) => api.patchKeyResult(this.workspaceId, goalId, keyResultId, request));
  }

  async removeKeyResult(goalId: string, keyResultId: string): Promise<void> {
    await this.#write((api) => api.removeKeyResult(this.workspaceId, goalId, keyResultId));
  }

  /**
   * Sets the value of a key result kept by hand: one request at a time for it, the
   * value asked for last sent last, then the goal read anew once.
   */
  async setValue(goalId: string, keyResultId: string, value: number): Promise<void> {
    this.#pendingValues.set(keyResultId, value);
    // Taken before anything is awaited, so that a second call joins this one's loop.
    if (this.#sendingValues.has(keyResultId)) return;
    this.#sendingValues.add(keyResultId);
    // A write like the others: a check-in posted meanwhile would snapshot the old value.
    this.#writes += 1;
    try {
      const api = await this.#api();
      if (!api) {
        this.#pendingValues.delete(keyResultId);
        return;
      }
      for (;;) {
        const next = this.#pendingValues.get(keyResultId);
        if (next === undefined) break;
        this.#pendingValues.delete(keyResultId);
        await api.patchKeyResult(this.workspaceId, goalId, keyResultId, { currentValue: next });
      }
    } catch (error) {
      this.#pendingValues.delete(keyResultId);
      this.#workspace.report('save', error);
    } finally {
      this.#writes -= 1;
      this.#sendingValues.delete(keyResultId);
      void this.refresh();
    }
  }

  checkIn(goalId: string, request: CreateGoalCheckinRequest): Promise<unknown> {
    return this.#write((api) => api.postCheckin(this.workspaceId, goalId, request));
  }

  async removeCheckin(goalId: string, checkinId: string): Promise<void> {
    await this.#write((api) => api.removeCheckin(this.workspaceId, goalId, checkinId));
  }

  /** Stops every read on its way: the screen is gone. */
  close(): void {
    this.#closed = true;
    this.#listRead.stop();
    this.#detailRead.stop();
    this.#pageRead.stop();
  }
}
