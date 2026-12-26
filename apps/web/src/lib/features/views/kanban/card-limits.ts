/**
 * How many cards a reader wants a column of a board to hold at most (a limit on
 * work in progress). It stops nothing: a column over it says so (CardLimit.svelte).
 *
 * The reader's own, remembered on the device (../own-choices.svelte.ts), for
 * each column of each view: a view grouped by another property has other
 * columns, and theirs have limits of their own.
 */
import { OwnChoices } from '../own-choices.svelte.ts';

/** More than any column is meant to hold, and room for three digits on its badge. */
export const MAX_CARD_LIMIT = 999;

export interface LimitedColumn {
  /** Who looks at the board: none without an account. */
  reader: string | undefined;
  viewId: string;
  /** The property the view is grouped by. */
  propertyId: string;
  optionId: string;
}

const limits = new OwnChoices('kanban-limit');

const partOf = ({ propertyId, optionId }: LimitedColumn): string => `${propertyId}:${optionId}`;

/** The limit a text says: a whole number from 1 to `MAX_CARD_LIMIT`; undefined for anything else. */
export function parseCardLimit(text: string): number | undefined {
  const digits = text.trim();
  if (!/^\d{1,3}$/.test(digits)) return undefined;
  const limit = Number(digits);
  return limit > 0 ? limit : undefined;
}

export function cardLimitOf(column: LimitedColumn): number | undefined {
  return parseCardLimit(limits.get(column.reader, column.viewId, partOf(column)) ?? '');
}

/** Gives the column a limit, or takes the one it has away (undefined). */
export function setCardLimit(column: LimitedColumn, limit: number | undefined): void {
  limits.set(column.reader, column.viewId, partOf(column), limit?.toString());
}
