/**
 * The routines of a workspace at the data boundary (`Backend.routines`): habits
 * and metrics with the reader's days, weekly streaks and, in a shared
 * workspace, the team's counts and rows. Fetched on demand when the routines
 * page or Today's strip opens, so no other screen carries their code.
 */

export type RoutineKind = 'check' | 'metric';
export type RoutineColor = 'green' | 'teal' | 'blue' | 'violet' | 'rose' | 'amber' | 'slate';

export const ROUTINE_COLORS: readonly RoutineColor[] = [
  'green',
  'teal',
  'blue',
  'violet',
  'rose',
  'amber',
  'slate',
];

export interface RoutineLog {
  date: string;
  value: number;
  note: string;
}

export interface RoutineTeam {
  participants: number;
  checkedInToday: number;
}

export interface RoutineView {
  id: string;
  workspaceId: string;
  createdBy?: string | null;
  title: string;
  icon: string;
  color: RoutineColor;
  kind: RoutineKind;
  unit: string;
  targetValue: number;
  targetDaysPerWeek: number;
  sortOrder: number;
  archivedAt?: number | null;
  createdAt: number;
  updatedAt: number;
  canEdit: boolean;
  logs: RoutineLog[];
  todayLog?: RoutineLog | null;
  currentWeeklyStreak: number;
  bestWeeklyStreak: number;
  thisWeekDone: number;
  team?: RoutineTeam | null;
}

export interface RoutineList {
  today: string;
  weekStart: string;
  from: string;
  to: string;
  shared: boolean;
  routines: RoutineView[];
}

export interface TodayRoutine {
  id: string;
  title: string;
  icon: string;
  color: RoutineColor;
  kind: RoutineKind;
  unit: string;
  targetValue: number;
  targetDaysPerWeek: number;
  todayValue: number;
  thisWeekDone: number;
  currentWeeklyStreak: number;
}

export interface TodayRoutines {
  today: string;
  routines: TodayRoutine[];
}

export interface RoutineTeamDay {
  date: string;
  value: number;
}

export interface RoutineParticipant {
  userId: string;
  thisWeekDone: number;
  checkedInToday: boolean;
  days: RoutineTeamDay[];
}

export interface RoutineParticipants {
  today: string;
  from: string;
  participants: RoutineParticipant[];
}

export interface CreateRoutineRequest {
  title: string;
  kind: RoutineKind;
  icon?: string;
  color?: RoutineColor;
  unit?: string;
  targetValue?: number | null;
  targetDaysPerWeek?: number | null;
}

export interface PatchRoutineRequest {
  title?: string | null;
  icon?: string | null;
  color?: RoutineColor | null;
  unit?: string | null;
  targetValue?: number | null;
  targetDaysPerWeek?: number | null;
  sortOrder?: number | null;
  archived?: boolean | null;
}

export interface PutRoutineLogRequest {
  value: number;
  note?: string | null;
}

export interface RoutinesApi {
  list(
    workspaceId: string,
    range?: { from: string; to: string },
    signal?: AbortSignal,
  ): Promise<RoutineList>;
  today(workspaceId: string, signal?: AbortSignal): Promise<TodayRoutines>;
  create(workspaceId: string, request: CreateRoutineRequest): Promise<RoutineView>;
  patch(workspaceId: string, routineId: string, request: PatchRoutineRequest): Promise<RoutineView>;
  remove(workspaceId: string, routineId: string): Promise<void>;
  putLog(
    workspaceId: string,
    routineId: string,
    date: string,
    request: PutRoutineLogRequest,
  ): Promise<RoutineView>;
  deleteLog(workspaceId: string, routineId: string, date: string): Promise<RoutineView>;
  participants(
    workspaceId: string,
    routineId: string,
    signal?: AbortSignal,
  ): Promise<RoutineParticipants>;
}

export interface RoutinesOfBackend {
  /** The routines of a workspace, imported on first use. */
  readonly routines?: () => Promise<RoutinesApi>;
}
