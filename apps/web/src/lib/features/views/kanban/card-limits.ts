/**
 * How many cards a reader wants a column of a board to hold at most (a limit on
 * work in progress). It stops nothing: a column over it says so (CardLimit.svelte).
 *
 * The reader's own: the view is not changed, and nothing of it goes to the
 * server. It is remembered on the device (lib/state/view-looks.ts) for each
 * column of each view, a key a column, so that two tabs that set two columns
 * keep both, and what another tab sets is followed here; a reader without an
 * account keeps it for the visit. A view grouped by another property has other
 * columns, and theirs have limits of their own.
 */
import { on } from 'svelte/events';
import { createSubscriber, SvelteMap } from 'svelte/reactivity';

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

/** What the device did not keep (no reader, storage off or full), by column: it lasts for the visit. */
const unkept = new SvelteMap<string, number | undefined>();

/** Has what is on the device read again, while a column shows its limit. */
let reread: (() => void) | undefined;
const followDevice = createSubscriber((update) => {
  reread = update;
  const off = on(window, 'storage', update);
  return () => {
    off();
    reread = undefined;
  };
});

const partOf = ({ viewId, propertyId, optionId }: LimitedColumn): string =>
  `${viewId}:${propertyId}:${optionId}`;

/** Names a column for its reader: the key its limit is kept under. */
export function limitKey(column: LimitedColumn): string {
  return lookKey(column.reader ?? '', LOOK, partOf(column));
}

/** The limit a text says: a whole number from 1 to `MAX_CARD_LIMIT`; undefined for anything else. */
export function parseCardLimit(text: string): number | undefined {
  const digits = text.trim();
  if (!/^\d{1,3}$/.test(digits)) return undefined;
  const limit = Number(digits);
  return limit > 0 ? limit : undefined;
}

export function cardLimitOf(column: LimitedColumn): number | undefined {
  const key = limitKey(column);
  if (unkept.has(key)) return unkept.get(key);
  followDevice();
  return column.reader ? parseCardLimit(readStored(key) ?? '') : undefined;
}

/** Gives the column a limit, or takes the one it has away (undefined). */
export function setCardLimit(column: LimitedColumn, limit: number | undefined): void {
  const key = limitKey(column);
  if (keepLook(column.reader, LOOK, partOf(column), limit?.toString() ?? null)) unkept.delete(key);
  else unkept.set(key, limit);
  reread?.();
}
