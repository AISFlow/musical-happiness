/**
 * The routines of one workspace as its screen shows them: read once and on
 * "Try again", a day written at once on the screen and then sent in the
 * order it was tapped (`DayWrites`), the server's answer to the last write of
 * a day merged in, and the day put back and the list read again when that
 * write fails. A
 * read answered while a day is on its way keeps the day as tapped: the write
 * is newer than what the read saw.
 */
import type {
  CreateRoutineRequest,
  PatchRoutineRequest,
  RoutineList,
  RoutineParticipants,
  RoutinesApi,
  RoutineView,
} from '$lib/state/routine-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { DayWrites } from './day-writes.ts';
import { ordered, reconciled, todayMismatch, withDay, type PendingDay } from './routine-view.ts';

interface Tapped extends PendingDay {
  readonly routineId: string;
}

export class RoutinesStore {
  list = $state.raw<RoutineList | undefined>(undefined);
  status = $state<'loading' | 'ready' | 'failed'>('loading');
  /** A day the server did not take, until the next write. */
  writeFailed = $state(false);
  /** Bumped after a day write settles so the team panel refreshes backfills too. */
  writesDone = $state(0);

  readonly #workspace: Workspace;
  readonly #workspaceId: string;
  readonly #writes = new DayWrites<Tapped | undefined>();
  #asked = 0;
  #settled = 0;
  #disposed = false;
  #stop: AbortController | undefined;

  constructor(workspace: Workspace, workspaceId: string) {
    this.#workspace = workspace;
    this.#workspaceId = workspaceId;
  }

  async #api(): Promise<RoutinesApi> {
    const load = this.#workspace.backend.routines;
    if (!load) throw new Error('routines are not offered here');
    return load();
  }

  routine(routineId: string): RoutineView | undefined {
    return this.list?.routines.find((one) => one.id === routineId);
  }

  #change(routineId: string, change: (view: RoutineView) => RoutineView | undefined): void {
    const list = this.list;
    if (!list) return;
    const routines = list.routines.flatMap((view) => {
      if (view.id !== routineId) return [view];
      const next = change(view);
      return next ? [next] : [];
    });
    this.list = { ...list, routines: ordered(routines) };
  }

  #pendingOf(routineId: string): Tapped[] {
    const list: Tapped[] = [];
    for (const one of this.#writes.tapped()) {
      if (one?.routineId === routineId) list.push(one);
    }
    return list;
  }

  #mergeAnswer(routineId: string, answer: RoutineView, date: string, today: string): void {
    const pending = this.#pendingOf(routineId);
    this.#change(routineId, (view) => reconciled(view, answer, date, pending, today));
  }

  async load(): Promise<void> {
    if (this.#disposed) return;
    this.#stop?.abort();
    const stop = new AbortController();
    this.#stop = stop;
    const turn = (this.#asked += 1);
    const settledAtStart = this.#settled;
    if (!this.list) this.status = 'loading';
    try {
      const list = await (await this.#api()).list(this.#workspaceId, undefined, stop.signal);
      if (turn !== this.#asked) return;
      if (this.#settled !== settledAtStart && this.list?.today === list.today) {
        await this.load();
        return;
      }
      this.list = { ...list, routines: ordered(list.routines) };
      for (const tapped of this.#writes.tapped()) {
        if (!tapped) continue;
        this.#change(tapped.routineId, (view) =>
          withDay(view, tapped.date, tapped.log, list.today),
        );
      }
      this.status = 'ready';
      if (this.#settled !== settledAtStart) void this.load();
    } catch {
      if (turn === this.#asked && !stop.signal.aborted) this.status = 'failed';
    }
  }

  /** Stops the read on its way: the screen is gone. */
  dispose(): void {
    this.#disposed = true;
    this.#asked += 1;
    this.#stop?.abort();
  }

  /** Writes the reader's `date` as `value` (0: takes it away) with `note`, kept if not given. */
  async setDay(routineId: string, date: string, value: number, note?: string): Promise<void> {
    const before = this.routine(routineId);
    const today = this.list?.today;
    if (!before || !today) return;
    const itemKey = `${routineId} ${date}`;
    const kept = before.logs.find((one) => one.date === date);
    const existing = this.#writes.pending(itemKey);
    const baseline = existing ? existing.before : kept;
    const log = value > 0 ? { date, value, note: note ?? kept?.note ?? '' } : undefined;
    this.writeFailed = false;
    this.#change(routineId, (view) => withDay(view, date, log, today));
    const workspaceId = this.#workspaceId;
    const outcome = await this.#writes.run(
      routineId,
      { routineId, date, before: baseline, log },
      async () => {
        const api = await this.#api();
        return log
          ? api.putLog(
              workspaceId,
              routineId,
              date,
              note === undefined ? { value: log.value } : { value: log.value, note: log.note },
            )
          : api.deleteLog(workspaceId, routineId, date);
      },
      itemKey,
    );
    this.#settled += 1;
    if (this.#disposed) return;
    const currentToday = this.list?.today ?? today;
    if (outcome.ok) {
      const answerLog = outcome.value.logs.find((one) => one.date === date);
      if (!outcome.itemLatest) {
        const pending = this.#writes.pending(itemKey);
        if (pending) this.#writes.updatePending(itemKey, { ...pending, before: answerLog });
      }
      this.#mergeAnswer(routineId, outcome.value, date, currentToday);
      if (date === this.list?.today && todayMismatch(outcome.value, date)) {
        this.#writes.markReload(routineId);
      }
      if (outcome.latest) {
        this.writesDone += 1;
        if (this.#writes.takeReload(routineId)) void this.load();
      }
    } else {
      if (outcome.itemLatest) {
        // What the server kept of the writes before is not known: shown as before the tap,
        // then read again once the routine's queue settles.
        const rollback = outcome.tapped ? outcome.tapped.before : baseline;
        this.writeFailed = true;
        this.#change(routineId, (view) => withDay(view, date, rollback, currentToday));
        this.#writes.markReload(routineId);
      }
      if (outcome.latest && this.#writes.takeReload(routineId)) void this.load();
    }
  }

  async create(request: CreateRoutineRequest): Promise<RoutineView> {
    const view = await (await this.#api()).create(this.#workspaceId, request);
    this.#settled += 1;
    if (this.#disposed) return view;
    const list = this.list;
    if (list) this.list = { ...list, routines: ordered([...list.routines, view]) };
    else void this.load();
    return view;
  }

  async patch(routineId: string, request: PatchRoutineRequest): Promise<void> {
    const outcome = await this.#writes.run(routineId, undefined, async () =>
      (await this.#api()).patch(this.#workspaceId, routineId, request),
    );
    this.#settled += 1;
    if (!outcome.ok) {
      if (!this.#disposed && outcome.latest && this.#writes.takeReload(routineId)) {
        void this.load();
      }
      throw outcome.error;
    }
    if (this.#disposed) return;
    const today = this.list?.today ?? '';
    this.#mergeAnswer(routineId, outcome.value, today, today);
    if (outcome.latest && this.#writes.takeReload(routineId)) void this.load();
    // An archived routine keeps no days on the screen; one brought back reads them again.
    if (request.archived === false) await this.load();
  }

  async remove(routineId: string): Promise<void> {
    const outcome = await this.#writes.run(routineId, undefined, async () =>
      (await this.#api()).remove(this.#workspaceId, routineId),
    );
    this.#settled += 1;
    if (!outcome.ok) {
      if (!this.#disposed && outcome.latest && this.#writes.takeReload(routineId)) {
        void this.load();
      }
      throw outcome.error;
    }
    if (this.#disposed) return;
    this.#writes.takeReload(routineId);
    this.#change(routineId, () => undefined);
  }

  async participants(routineId: string, signal?: AbortSignal): Promise<RoutineParticipants> {
    return (await this.#api()).participants(this.#workspaceId, routineId, signal);
  }
}
