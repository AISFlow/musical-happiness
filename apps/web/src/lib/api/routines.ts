/**
 * Server HTTP implementation of `/api/v1/w/{workspaceId}/routines/*` and
 * `/today/routines`. Loaded on demand (`ServerRequests.routines`), so the boot
 * and every other screen carry none of it.
 */
import type {
  CreateRoutineRequest,
  PatchRoutineRequest,
  PutRoutineLogRequest,
  RoutineList,
  RoutineParticipants,
  RoutinesApi,
  RoutineView,
  TodayRoutines,
} from '../state/routine-types.ts';

import type { Schemas } from './convert.ts';
import type { Http, RequestOptions } from './http.ts';
import { underWorkspace } from './requests.ts';

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type All<T extends readonly true[]> = T;
export type RoutineTypesAgree = All<
  [
    Same<RoutineView, Schemas['RoutineView']>,
    Same<RoutineList, Schemas['RoutineList']>,
    Same<TodayRoutines, Schemas['TodayRoutines']>,
    Same<RoutineParticipants, Schemas['RoutineParticipants']>,
    Same<CreateRoutineRequest, Schemas['CreateRoutine']>,
    Same<PatchRoutineRequest, Schemas['PatchRoutine']>,
    Same<PutRoutineLogRequest, Schemas['PutRoutineLog']>,
  ]
>;

const withSignal = (signal?: AbortSignal): RequestOptions => (signal ? { signal } : {});

export class ServerRoutines implements RoutinesApi {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  #ask<T>(
    path: Parameters<typeof underWorkspace>[0],
    params: Record<string, string>,
    options: RequestOptions = {},
  ): Promise<T> {
    return this.#http.request<T>(underWorkspace(path), params, options);
  }

  list(
    workspaceId: string,
    range?: { from: string; to: string },
    signal?: AbortSignal,
  ): Promise<RoutineList> {
    return this.#ask<Schemas['RoutineList']>(
      '/routines',
      { workspaceId },
      { ...withSignal(signal), ...(range ? { query: range } : {}) },
    );
  }

  today(workspaceId: string, signal?: AbortSignal): Promise<TodayRoutines> {
    return this.#ask<Schemas['TodayRoutines']>(
      '/today/routines',
      { workspaceId },
      withSignal(signal),
    );
  }

  create(workspaceId: string, request: CreateRoutineRequest): Promise<RoutineView> {
    const json: Schemas['CreateRoutine'] = request;
    return this.#ask<Schemas['RoutineView']>(
      '/routines',
      { workspaceId },
      { method: 'POST', json },
    );
  }

  patch(
    workspaceId: string,
    routineId: string,
    request: PatchRoutineRequest,
  ): Promise<RoutineView> {
    const json: Schemas['PatchRoutine'] = request;
    return this.#ask<Schemas['RoutineView']>(
      '/routines/{routineId}',
      { workspaceId, routineId },
      { method: 'PATCH', json },
    );
  }

  async remove(workspaceId: string, routineId: string): Promise<void> {
    await this.#ask('/routines/{routineId}', { workspaceId, routineId }, { method: 'DELETE' });
  }

  putLog(
    workspaceId: string,
    routineId: string,
    date: string,
    request: PutRoutineLogRequest,
  ): Promise<RoutineView> {
    const json: Schemas['PutRoutineLog'] = request;
    return this.#ask<Schemas['RoutineView']>(
      '/routines/{routineId}/logs/{logDate}',
      { workspaceId, routineId, logDate: date },
      { method: 'PUT', json },
    );
  }

  deleteLog(workspaceId: string, routineId: string, date: string): Promise<RoutineView> {
    return this.#ask<Schemas['RoutineView']>(
      '/routines/{routineId}/logs/{logDate}',
      { workspaceId, routineId, logDate: date },
      { method: 'DELETE' },
    );
  }

  participants(
    workspaceId: string,
    routineId: string,
    signal?: AbortSignal,
  ): Promise<RoutineParticipants> {
    return this.#ask<Schemas['RoutineParticipants']>(
      '/routines/{routineId}/participants',
      { workspaceId, routineId },
      withSignal(signal),
    );
  }
}
