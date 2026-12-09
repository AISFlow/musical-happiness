/**
 * The goals of a workspace as the server's contract has them (`Goal*`, `KeyResult*`
 * and `CreateGoal*` schemas of `contracts/openapi.json`): goals, their key results,
 * weekly check-ins and the requests that make and change them. Written out here, in
 * the lowest layer, so that the pure code of the goals screen (`goal-view.ts`) can use
 * them; `api/goals.ts` checks each against the generated contract, so they cannot drift.
 */
/** Where a goal stands: three lights for a goal under way, and two ends. */
export type GoalStatus = 'on_track' | 'at_risk' | 'off_track' | 'achieved' | 'dropped';
/** The light a check-in gives its goal. */
export type CheckinStatus = 'on_track' | 'at_risk' | 'off_track' | 'achieved';
/** Where a key result's value comes from. */
export type KeyResultSource = 'manual' | 'board_cards_done' | 'board_cards_percent' | 'time_hours';

export interface Goal {
  id: string;
  workspaceId: string;
  parentGoalId: string | null;
  ownerUserId: string;
  createdBy: string;
  title: string;
  description: string;
  periodLabel: string;
  startDate: string | null;
  dueDate: string | null;
  status: GoalStatus;
  sortOrder: number;
  archivedAt: number | null;
  createdAt: number;
  updatedAt: number;
}

export interface KeyResultView {
  id: string;
  goalId: string;
  title: string;
  unit: string;
  startValue: number;
  currentValue: number;
  targetValue: number;
  weight: number;
  sourceKind: KeyResultSource;
  /** The board it reads, for a reader who reads that board. */
  sourceContainerId: string | null;
  sourceTitle: string | null;
  /** `false` when the reader may not read the source: the value is the last synced. */
  sourceReadable: boolean;
  /** Whether `currentValue` was read from the source for this answer. */
  live: boolean;
  syncedAt: number | null;
  progressPercent: number;
  sortOrder: number;
  createdAt: number;
  updatedAt: number;
}

export interface GoalCheckin {
  id: string;
  goalId: string;
  authorId: string;
  status: CheckinStatus;
  progressPercent: number;
  progressNote: string;
  blockersNote: string;
  nextFocusNote: string;
  createdAt: number;
}

export interface GoalView {
  goal: Goal;
  progressPercent: number;
  keyResults: KeyResultView[];
  latestCheckin: GoalCheckin | null;
  needsCheckin: boolean;
}

export interface GoalList {
  goals: GoalView[];
  periods: string[];
  activeCount: number;
  activeLimit: number;
}

export interface GoalProgressPoint {
  postedAt: number;
  progressPercent: number;
  status: CheckinStatus;
}

export interface GoalDetail {
  view: GoalView;
  childGoalIds: string[];
  history: GoalProgressPoint[];
}

export interface GoalCheckinPage {
  checkins: GoalCheckin[];
  nextCursor: string | null;
}

export interface PostedGoalCheckin {
  checkin: GoalCheckin;
  goal: GoalView;
}

export interface CreateGoalRequest {
  title: string;
  description?: string;
  periodLabel?: string;
  startDate?: string | null;
  dueDate?: string | null;
  parentGoalId?: string | null;
  ownerUserId?: string | null;
  status?: GoalStatus | null;
}

export interface PatchGoalRequest {
  title?: string | null;
  description?: string | null;
  periodLabel?: string | null;
  startDate?: string | null;
  dueDate?: string | null;
  parentGoalId?: string | null;
  ownerUserId?: string | null;
  status?: GoalStatus | null;
  sortOrder?: number | null;
  archived?: boolean | null;
}

export interface CreateKeyResultRequest {
  title: string;
  unit?: string;
  startValue?: number | null;
  currentValue?: number | null;
  targetValue?: number | null;
  weight?: number | null;
  sourceKind?: KeyResultSource | null;
  sourceContainerId?: string | null;
}

export interface PatchKeyResultRequest {
  title?: string | null;
  unit?: string | null;
  startValue?: number | null;
  currentValue?: number | null;
  targetValue?: number | null;
  weight?: number | null;
  sourceKind?: KeyResultSource | null;
  sourceContainerId?: string | null;
  sortOrder?: number | null;
}

export interface CreateGoalCheckinRequest {
  status: CheckinStatus;
  progressNote?: string;
  blockersNote?: string;
  nextFocusNote?: string;
  progressPercent?: number | null;
}
