/** What a row of the reader's work may ask for: where its card is, and its quick actions. */
import type { CalendarDate } from '$lib/logic/dates.ts';
import type { DUE_PRESETS } from '$lib/logic/my-work-actions.ts';
import type { WorkItem } from '$lib/logic/my-work.ts';

export interface WorkActions {
  /** The address of a card on its board. */
  readonly href: (item: WorkItem) => string;
  readonly open: (item: WorkItem) => void;
  readonly toggle: (item: WorkItem) => void;
  /** Due on the day of a preset; without one, on none. */
  readonly reschedule: (item: WorkItem, preset: (typeof DUE_PRESETS)[number] | undefined) => void;
  readonly claim: (item: WorkItem) => void;
  readonly nameOf: (userId: string) => string;
  readonly dateOf: (day: CalendarDate) => string;
}
