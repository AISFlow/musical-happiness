/**
 * Server HTTP implementation of `/api/v1/w/{workspaceId}/goals/*`. Imported on first
 * use (`ServerRequests.goals`), so that sign-in, the shell, boards and wikis carry
 * none of it.
 */
import type {
  CreateGoalCheckinRequest,
  CreateGoalRequest,
  CreateKeyResultRequest,
  GoalCheckinPage,
  GoalDetail,
  GoalList,
  GoalsApi,
  GoalView,
  KeyResultView,
  ListGoalsQuery,
  PatchGoalRequest,
  PatchKeyResultRequest,
  PostedGoalCheckin,
} from '../state/goal-types.ts';
import type { TodayGoalCheckin } from '../state/backend.ts';

import type { Schemas } from './convert.ts';
import type { Http, RequestOptions } from './http.ts';
import { underWorkspace } from './requests.ts';

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type All<T extends readonly true[]> = T;
export type GoalTypesAgree = All<
  [
    Same<GoalView, Schemas['GoalView']>,
    Same<GoalList, Schemas['GoalList']>,
    Same<GoalDetail, Schemas['GoalDetail']>,
    Same<KeyResultView, Schemas['KeyResultView']>,
    Same<GoalCheckinPage, Schemas['GoalCheckinPage']>,
    Same<PostedGoalCheckin, Schemas['PostedGoalCheckin']>,
    Same<TodayGoalCheckin, Schemas['TodayGoalCheckin']>,
    Same<CreateGoalRequest, Schemas['CreateGoal']>,
    Same<PatchGoalRequest, Schemas['PatchGoal']>,
    Same<CreateKeyResultRequest, Schemas['CreateKeyResult']>,
    Same<PatchKeyResultRequest, Schemas['PatchKeyResult']>,
    Same<CreateGoalCheckinRequest, Schemas['CreateGoalCheckin']>,
  ]
>;

export class ServerGoals implements GoalsApi {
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

  list(workspaceId: string, query: ListGoalsQuery, signal?: AbortSignal): Promise<GoalList> {
    return this.#ask<Schemas['GoalList']>(
      '/goals',
      { workspaceId },
      {
        query: {
          period: query.period,
          status: query.status,
          includeArchived:
            query.includeArchived === undefined ? undefined : String(query.includeArchived),
          q: query.q,
        },
        ...(signal ? { signal } : {}),
      },
    );
  }

  get(workspaceId: string, goalId: string, signal?: AbortSignal): Promise<GoalDetail> {
    return this.#ask<Schemas['GoalDetail']>(
      '/goals/{goalId}',
      { workspaceId, goalId },
      signal ? { signal } : {},
    );
  }

  create(workspaceId: string, request: CreateGoalRequest): Promise<GoalView> {
    const json: Schemas['CreateGoal'] = request;
    return this.#ask<Schemas['GoalView']>('/goals', { workspaceId }, { method: 'POST', json });
  }

  patch(workspaceId: string, goalId: string, request: PatchGoalRequest): Promise<GoalView> {
    const json: Schemas['PatchGoal'] = request;
    return this.#ask<Schemas['GoalView']>(
      '/goals/{goalId}',
      { workspaceId, goalId },
      { method: 'PATCH', json },
    );
  }

  async remove(workspaceId: string, goalId: string): Promise<void> {
    await this.#ask('/goals/{goalId}', { workspaceId, goalId }, { method: 'DELETE' });
  }

  createKeyResult(
    workspaceId: string,
    goalId: string,
    request: CreateKeyResultRequest,
  ): Promise<KeyResultView> {
    const json: Schemas['CreateKeyResult'] = request;
    return this.#ask<Schemas['KeyResultView']>(
      '/goals/{goalId}/key-results',
      { workspaceId, goalId },
      { method: 'POST', json },
    );
  }

  patchKeyResult(
    workspaceId: string,
    goalId: string,
    keyResultId: string,
    request: PatchKeyResultRequest,
  ): Promise<KeyResultView> {
    const json: Schemas['PatchKeyResult'] = request;
    return this.#ask<Schemas['KeyResultView']>(
      '/goals/{goalId}/key-results/{keyResultId}',
      { workspaceId, goalId, keyResultId },
      { method: 'PATCH', json },
    );
  }

  async removeKeyResult(workspaceId: string, goalId: string, keyResultId: string): Promise<void> {
    await this.#ask(
      '/goals/{goalId}/key-results/{keyResultId}',
      { workspaceId, goalId, keyResultId },
      { method: 'DELETE' },
    );
  }

  checkins(
    workspaceId: string,
    goalId: string,
    cursor: string | undefined,
    signal?: AbortSignal,
  ): Promise<GoalCheckinPage> {
    return this.#ask<Schemas['GoalCheckinPage']>(
      '/goals/{goalId}/checkins',
      { workspaceId, goalId },
      { query: { cursor }, ...(signal ? { signal } : {}) },
    );
  }

  postCheckin(
    workspaceId: string,
    goalId: string,
    request: CreateGoalCheckinRequest,
  ): Promise<PostedGoalCheckin> {
    const json: Schemas['CreateGoalCheckin'] = request;
    return this.#ask<Schemas['PostedGoalCheckin']>(
      '/goals/{goalId}/checkins',
      { workspaceId, goalId },
      { method: 'POST', json },
    );
  }

  async removeCheckin(workspaceId: string, goalId: string, checkinId: string): Promise<void> {
    await this.#ask(
      '/goals/{goalId}/checkins/{checkinId}',
      { workspaceId, goalId, checkinId },
      { method: 'DELETE' },
    );
  }
}
