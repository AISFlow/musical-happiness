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
  RoutineLog,
  RoutineParticipants,
  RoutinesApi,
  RoutineView,
} from '$lib/state/routine-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { DayWrites } from './day-writes.ts';
import { merged, ordered, withDay } from './routine-view.ts';

interface Tapped {
  readonly routineId: string;
  readonly date: string;
  readonly log: RoutineLog | undefined;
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
  readonly #writes = new DayWrites<Tapped>();
  #asked = 0;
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

  async load(): Promise<void> {
    if (this.#disposed) return;
    this.#stop?.abort();
    const stop = new AbortController();
    this.#stop = stop;
    const turn = (this.#asked += 1);
    if (!this.list) this.status = 'loading';
    try {
      const list = await (await this.#api()).list(this.#workspaceId, undefined, stop.signal);
      if (turn !== this.#asked) return;
      this.list = { ...list, routines: ordered(list.routines) };
      for (const tapped of this.#writes.tapped()) {
        this.#change(tapped.routineId, (view) =>
          withDay(view, tapped.date, tapped.log, list.today),
        );
      }
      this.status = 'ready';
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
    const kept = before.logs.find((one) => one.date === date);
    const log = value > 0 ? { date, value, note: note ?? kept?.note ?? '' } : undefined;
    const key = `${routineId} ${date}`;
    this.writeFailed = false;
    this.#change(routineId, (view) => withDay(view, date, log, today));
    const workspaceId = this.#workspaceId;
    const outcome = await this.#writes.run(key, { routineId, date, log }, async () => {
      const api = await this.#api();
      return log
        ? api.putLog(workspaceId, routineId, date, { value: log.value, note: log.note })
        : api.deleteLog(workspaceId, routineId, date);
    });
    if (this.#disposed || !outcome.latest) return;
    if (outcome.ok) {
      this.#change(routineId, (view) => {
        let next = merged(view, outcome.value, date);
        for (const tapped of this.#writes.tapped()) {
          if (tapped.routineId === routineId && tapped.date !== date) {
            next = withDay(next, tapped.date, tapped.log, today);
          }
        }
        return next;
      });
      this.writesDone += 1;
    } else {
      // What the server kept of the writes before is not known: shown as before the tap,
      // then read again.
      this.writeFailed = true;
      this.#change(routineId, (view) => withDay(view, date, kept, today));
      void this.load();
    }
  }

  async create(request: CreateRoutineRequest): Promise<RoutineView> {
    const view = await (await this.#api()).create(this.#workspaceId, request);
    const list = this.list;
    if (list) this.list = { ...list, routines: ordered([...list.routines, view]) };
    return view;
  }

  async patch(routineId: string, request: PatchRoutineRequest): Promise<void> {
    const answer = await (await this.#api()).patch(this.#workspaceId, routineId, request);
    const today = this.list?.today ?? '';
    this.#change(routineId, (view) => merged(view, answer, today));
    // An archived routine keeps no days on the screen; one brought back reads them again.
    if (request.archived === false) await this.load();
  }

  async remove(routineId: string): Promise<void> {
    await (await this.#api()).remove(this.#workspaceId, routineId);
    this.#change(routineId, () => undefined);
  }

  async participants(routineId: string, signal?: AbortSignal): Promise<RoutineParticipants> {
    return (await this.#api()).participants(this.#workspaceId, routineId, signal);
  }
}
