/** The words of the reader's work: its lenses, groups, orders and days. */
import { m } from '$lib/i18n/paraglide/messages.js';
import { addDays, type CalendarDate } from '$lib/logic/dates.ts';
import { displayCalendarDate, type DisplayContext } from '$lib/logic/format.ts';
import type { WorkClaim } from '$lib/logic/my-work-actions.ts';
import type { WorkGroupOf } from '$lib/logic/my-work-list.ts';
import type { DueWindow, WorkGrouping, WorkLens, WorkSorting } from '$lib/logic/my-work.ts';

import type { TriageOutcome } from './my-work-triage.svelte.ts';

type Words = () => string;

export const LENS_NAMES: Record<WorkLens, Words> = {
  assigned: m.my_work_lens_assigned,
  due: m.my_work_lens_due,
  unassigned: m.my_work_lens_unassigned,
  completed: m.my_work_lens_completed,
};

export const LENS_EMPTY: Record<WorkLens, Words> = {
  assigned: m.my_work_empty_assigned,
  due: m.my_work_empty_due,
  unassigned: m.my_work_empty_unassigned,
  completed: m.my_work_empty_completed,
};

export const GROUPING_NAMES: Record<WorkGrouping, Words> = {
  due: m.my_work_by_due,
  board: m.my_work_board,
  status: m.my_work_by_status,
};

export const SORTING_NAMES: Record<WorkSorting, Words> = {
  due: m.my_work_by_due,
  updated: m.my_work_by_updated,
  board: m.my_work_by_board,
};

export const WINDOW_NAMES: Record<DueWindow, Words> = {
  overdue: m.my_work_overdue,
  today: m.today_move_today,
  week: m.my_work_due_week,
  later: m.my_work_due_later,
  none: m.my_work_due_none,
  past: m.my_work_due_past,
};

export const boardTitle = (title: string): string => title || m['Sidebar.untitled-board']();
export const cardTitle = (title: string): string => title || m['KanbanCard.untitled']();

export function groupName(of: WorkGroupOf): string {
  switch (of.by) {
    case 'due':
      return WINDOW_NAMES[of.window]();
    case 'board':
      return boardTitle(of.board.title);
    case 'status':
      return of.status?.label ?? m.my_work_no_status();
    case 'done':
      return m.my_work_lens_completed();
  }
}

/** A day as said today: by its name where it is this one or the next, else by its date. */
export function dayName(day: CalendarDate, today: CalendarDate, context: DisplayContext): string {
  if (day === today) return m.today_move_today();
  if (day === addDays(today, 1)) return m.today_move_tomorrow();
  return displayCalendarDate(day, context);
}

/** How an action on the cards chosen went: nothing is said of what there was none of. */
export function runText({ updated, failed, kept, skipped }: TriageOutcome): string {
  return [
    (updated > 0 || failed + skipped === 0) && m.my_work_batch_updated({ count: updated }),
    failed > 0 && m.my_work_batch_failed({ count: failed }),
    kept > 0 && m.my_work_batch_kept(),
    skipped > 0 && m.my_work_batch_skipped({ count: skipped }),
  ]
    .filter(Boolean)
    .join(' ');
}

/** What the button for whose a card is does; `name` is of who has it now. */
export function claimLabel(claim: WorkClaim, property: string, name: string): string {
  if (claim === 'unassign') return m.my_work_unassign({ property });
  return claim === 'take' ? m.my_work_take({ name, property }) : m.my_work_claim({ property });
}
