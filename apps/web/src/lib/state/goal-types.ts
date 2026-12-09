/**
 * The goals of a workspace (`/w/{workspaceId}/goals`) as the client has them: goals,
 * their key results and weekly check-ins, and the API that reads and writes them,
 * imported on first use (`GoalsOfBackend.goals`) so that no other screen carries it.
 * The wire shapes are in `logic/goal-wire.ts`.
 */
import type {
  CreateGoalCheckinRequest,
  CreateGoalRequest,
  CreateKeyResultRequest,
  GoalCheckinPage,
  GoalDetail,
  GoalList,
  GoalStatus,
  GoalView,
  KeyResultView,
  PatchGoalRequest,
  PatchKeyResultRequest,
  PostedGoalCheckin,
} from '../logic/goal-wire.ts';

export type * from '../logic/goal-wire.ts';

/** What a listing of the goals asks for. */
export interface ListGoalsQuery {
  period?: string | undefined;
  status?: GoalStatus | undefined;
  includeArchived?: boolean | undefined;
  q?: string | undefined;
}

export interface GoalsApi {
  list(workspaceId: string, query: ListGoalsQuery, signal?: AbortSignal): Promise<GoalList>;
  get(workspaceId: string, goalId: string, signal?: AbortSignal): Promise<GoalDetail>;
  create(workspaceId: string, request: CreateGoalRequest): Promise<GoalView>;
  patch(workspaceId: string, goalId: string, request: PatchGoalRequest): Promise<GoalView>;
  remove(workspaceId: string, goalId: string): Promise<void>;
  createKeyResult(
    workspaceId: string,
    goalId: string,
    request: CreateKeyResultRequest,
  ): Promise<KeyResultView>;
  patchKeyResult(
    workspaceId: string,
    goalId: string,
    keyResultId: string,
    request: PatchKeyResultRequest,
  ): Promise<KeyResultView>;
  removeKeyResult(workspaceId: string, goalId: string, keyResultId: string): Promise<void>;
  checkins(
    workspaceId: string,
    goalId: string,
    cursor: string | undefined,
    signal?: AbortSignal,
  ): Promise<GoalCheckinPage>;
  postCheckin(
    workspaceId: string,
    goalId: string,
    request: CreateGoalCheckinRequest,
  ): Promise<PostedGoalCheckin>;
  removeCheckin(workspaceId: string, goalId: string, checkinId: string): Promise<void>;
}

export interface GoalsOfBackend {
  /** The goals of a workspace, imported on first use; absent where there are none. */
  readonly goals?: () => Promise<GoalsApi>;
}
