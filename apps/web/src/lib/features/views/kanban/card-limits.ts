/**
 * How many cards a reader wants a column of a board to hold at most (a limit on
 * work in progress). It stops nothing: a column over it says so (CardLimit.svelte).
 *
 * The reader's own: the view is not changed, and nothing of it goes to the
 * server. It is remembered on the device (lib/state/view-looks.ts) for each
 * column of each view, a key a column, so that two tabs that set two columns
 * keep both; a reader without an account keeps it for the visit. A view grouped
 * by another property has other columns, and theirs have limits of their own.
 */
import { SvelteMap } from 'svelte/reactivity';

import { readStored } from '$lib/device-storage.ts';
import { keepLook, lookKey } from '$lib/state/view-looks.ts';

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

const LOOK = 'kanban-limit';

/** What was set on this page, by reader and column; undefined for a limit taken away. */
const chosen = new SvelteMap<string, number | undefined>();

const partOf = ({ viewId, propertyId, optionId }: LimitedColumn): string =>
  `${viewId}:${propertyId}:${optionId}`;
const slotOf = (column: LimitedColumn): string => `${column.reader ?? ''}:${partOf(column)}`;

/** The limit a text says: a whole number from 1 to `MAX_CARD_LIMIT`; undefined for anything else. */
export function parseCardLimit(text: string): number | undefined {
  const digits = text.trim();
  if (!/^\d{1,3}$/.test(digits)) return undefined;
  const limit = Number(digits);
  return limit > 0 ? limit : undefined;
}

export function cardLimitOf(column: LimitedColumn): number | undefined {
  const slot = slotOf(column);
  if (chosen.has(slot)) return chosen.get(slot);
  const { reader } = column;
  return reader
    ? parseCardLimit(readStored(lookKey(reader, LOOK, partOf(column))) ?? '')
    : undefined;
}

/** Gives the column a limit, or takes the one it has away (undefined). */
export function setCardLimit(column: LimitedColumn, limit: number | undefined): void {
  chosen.set(slotOf(column), limit);
  // Storage off or full, no reader, or another signed in here since: kept for the visit.
  keepLook(column.reader, LOOK, partOf(column), limit?.toString() ?? null);
}
