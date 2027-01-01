/** What a row of the reader's work may ask for: where its card is, and its quick actions. */
import type { CalendarDate } from '$lib/logic/dates.ts';
import type { DUE_PRESETS } from '$lib/logic/my-work-actions.ts';
import type { WorkItem } from '$lib/logic/my-work.ts';

export interface WorkActions {
  /** The address of a card on its board. */
  readonly href: (item: WorkItem) => string;
  readonly open: (item: WorkItem) => void;
  /** Takes the card in among those chosen, or out. */
  readonly choose: (item: WorkItem) => void;
  readonly toggle: (item: WorkItem) => void;
  /** Due on the day of a preset; without one, on none. */
  readonly reschedule: (item: WorkItem, preset: (typeof DUE_PRESETS)[number] | undefined) => void;
  readonly claim: (item: WorkItem) => void;
  /** Puts the card in the reader's plan of today; none where they have no plan here. */
  readonly plan: ((item: WorkItem) => void) | undefined;
  /** Sets the reader's focus timer going on the card; none where they have none here. */
  readonly focus: ((item: WorkItem) => void) | undefined;
  readonly nameOf: (userId: string) => string;
  readonly dateOf: (day: CalendarDate) => string;
}

/** When a card planned for today starts, or why it is not: no free time, or a browser that refused. */
export type PlannedCard = { readonly at: number } | 'no-room' | 'refused';

/** What the page has of the reader's own day, which is another feature's (`MyWorkPage`). */
export interface WorkDay {
  readonly isPlannedToday?: ((cardId: string) => boolean) | undefined;
  /** Plans the card at the next free time there is as its turn comes, among the reader's tabs. */
  readonly onPlanToday?: ((cardId: string) => Promise<PlannedCard>) | undefined;
  /** Whether the timer was set going. */
  readonly onFocusCard?: ((item: WorkItem) => Promise<boolean>) | undefined;
}
