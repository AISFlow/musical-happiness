/** What the page of the routines has of the reader's own day, which is another feature's. */

/** When a routine planned for today starts, or why it is not: no free time, or a browser that refused. */
export type PlannedRoutine = { readonly at: number } | 'no-room' | 'refused';

/** The reader's plan of today and their focus timer, as the page gives them (`RoutinesPage`). */
export interface RoutineLoop {
  readonly isPlannedToday: (routineId: string) => boolean;
  /** Plans the routine at the next free time there is as its turn comes, among the reader's tabs. */
  readonly onPlanToday: (routineId: string) => Promise<PlannedRoutine>;
  /** Sets the focus timer going on the routine; whether it was. */
  readonly onFocus: (routine: { readonly id: string; readonly title: string }) => Promise<boolean>;
}
