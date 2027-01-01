/**
 * The reader's plan of today as the course's screens reach it. It is the hub's
 * (`features/today`), which they may not import: the app hands it in (`app/lecture-planner.ts`).
 */
import type { CalendarDate } from '$lib/logic/dates.ts';

export interface PlannedLecture {
  readonly unitId: string;
  /** How long it takes at the reader's pace; 0 where that is not known. */
  readonly minutes: number;
}

/** What became of the lectures given to the plan. */
export interface LecturesPlanned {
  readonly added: number;
  /** In the plan before, and left where they are. */
  readonly already: number;
  /** Not put in: the day has no free time that long, or holds no more. */
  readonly left: number;
  /** Whether the browser has kept the plan: where it has not, nothing was put in it. */
  readonly kept: boolean;
}

export interface LecturePlanner {
  /** The day the plan is of. */
  readonly date: CalendarDate;
  /**
   * Gives each lecture that is not in the plan the next free time. Another tab may be at the plan:
   * which lectures they are is asked as the turn comes, and the time is the one it is by then.
   */
  readonly add: (lectures: () => readonly PlannedLecture[]) => Promise<LecturesPlanned>;
  /** The hub of today in the workspace the plan is of. */
  readonly href: string;
  readonly onOpen: () => void;
}
