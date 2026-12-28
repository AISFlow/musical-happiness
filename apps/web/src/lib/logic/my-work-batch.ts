/**
 * One action on several cards of the reader's work: what it writes to each, which are as asked
 * already, and which it cannot change. The cards may be of boards with other properties and
 * other rights, so each is asked by the rules of its own.
 */
import type { CalendarDate } from './dates.ts';
import {
  claimOf,
  claimPatch,
  donePatch,
  dueDayPatch,
  leavePatch,
  type WorkPatch,
} from './my-work-actions.ts';
import type { WorkItem } from './my-work.ts';
import type { ReschedulePreset } from './today-reschedule.ts';

/** The days offered at a press; any other is picked. */
export const BATCH_DAYS = ['today', 'tomorrow', 'nextMonday'] as const satisfies ReschedulePreset[];

export type BatchAction =
  /** Due on `day`; without one, on none. */
  | { readonly kind: 'due'; readonly day: CalendarDate | undefined }
  | { readonly kind: 'done' | 'claim' | 'unassign' };

export interface WorkChange {
  readonly item: WorkItem;
  readonly patch: WorkPatch;
}

export interface BatchPlan {
  readonly changes: readonly WorkChange[];
  /** The cards that are as asked already. */
  readonly settled: readonly string[];
  /** The cards whose board the reader may not edit, or has no property for this. */
  readonly skipped: readonly string[];
}

/** For whom, and by whose clock. */
export interface BatchReader {
  readonly me: string;
  readonly timeZone: string;
}

/** What the action writes to a card; `settled` where there is nothing left to write. */
function stepOf(
  item: WorkItem,
  action: BatchAction,
  { me, timeZone }: BatchReader,
): WorkPatch | 'settled' | undefined {
  if (!item.on.canEdit) return undefined;
  if (action.kind === 'due') {
    if (item.on.due && item.dueDay === action.day) return 'settled';
    return dueDayPatch(item, action.day, timeZone);
  }
  if (action.kind === 'done') return item.done ? 'settled' : donePatch(item);
  if (item.on.people.length === 0) return undefined;
  // The button of a row turns whose a card is to and fro, by one property. Of several, each goes
  // the one way, and out of every property: a card is the reader's (`assignees`) by any.
  if (action.kind === 'unassign') {
    return item.assignees.includes(me) ? leavePatch(item, me) : 'settled';
  }
  return claimOf(item, me) === 'unassign' ? 'settled' : claimPatch(item, me);
}

export function planBatch(
  items: readonly WorkItem[],
  action: BatchAction,
  reader: BatchReader,
): BatchPlan {
  const changes: WorkChange[] = [];
  const settled: string[] = [];
  const skipped: string[] = [];
  for (const item of items) {
    const step = stepOf(item, action, reader);
    if (step === 'settled') settled.push(item.card.id);
    else if (step) changes.push({ item, patch: step });
    else skipped.push(item.card.id);
  }
  return { changes, settled, skipped };
}

/** Runs `work` on each of `items` in their order, no more than `atOnce` at a time. */
export async function eachInTurn<T>(
  items: readonly T[],
  atOnce: number,
  work: (item: T) => Promise<void>,
): Promise<void> {
  const waiting = items.values();
  const worker = async (): Promise<void> => {
    for (const item of waiting) await work(item);
  };
  await Promise.all(Array.from({ length: Math.min(atOnce, items.length) }, worker));
}
