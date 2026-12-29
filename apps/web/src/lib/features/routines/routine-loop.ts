/** What the page of the routines has of the reader's own day, which is another feature's. */

/** When a routine was put in the plan of today, and whether the browser keeps that plan. */
export interface PlannedRoutine {
  readonly at: number;
  readonly kept: boolean;
}

/** The reader's plan of today and their focus timer, as the page gives them (`RoutinesPage`). */
export interface RoutineLoop {
  readonly isPlannedToday: (routineId: string) => boolean;
  /** Plans the routine at the next free time; undefined where today has none left. */
  readonly onPlanToday: (routineId: string) => PlannedRoutine | undefined;
  /** Sets the focus timer going on the routine; whether it was. */
  readonly onFocus: (routine: { readonly id: string; readonly title: string }) => Promise<boolean>;
}
