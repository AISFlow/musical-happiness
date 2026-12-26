/**
 * The keys that go through the articles of the reader without a mouse: `j` and `k` to the
 * next and the previous one, `s` for its star, `e` to archive it.
 */
import { inField, isComposing, isLetterKey } from '$lib/keys.ts';
import { overlayOpen } from '$lib/layout/back.svelte.ts';
import type { ReaderFilter, ReaderItem } from '$lib/state/reader-types.ts';

export type ReaderCommand = 'next' | 'previous' | 'star' | 'archive';

const COMMANDS: readonly (readonly [letter: string, command: ReaderCommand])[] = [
  ['j', 'next'],
  ['k', 'previous'],
  ['s', 'star'],
  ['e', 'archive'],
];

/** What is open over the page and has the keys to itself. */
const OVER_THE_PAGE =
  ':is([role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]):not([hidden], [data-state="closed"])';

/**
 * What a press asks of the reader: nothing with a modifier, held down, typed into a field or
 * while an input method composes, taken by what has the focus, or with something open over
 * the page. The focus may be outside the reader: it stays on the link of the sidebar that
 * opened it. Hangul's layout has the same keys.
 */
export function readerCommand(event: KeyboardEvent): ReaderCommand | undefined {
  if (event.defaultPrevented || event.repeat || isComposing(event)) return undefined;
  if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return undefined;
  if (inField(event.target)) return undefined;
  const command = COMMANDS.find(([letter]) => isLetterKey(event, letter))?.[1];
  if (!command || overlayOpen() || document.querySelector(OVER_THE_PAGE)) return undefined;
  return command;
}

type Row = Pick<ReaderItem, 'id'>;

/** Whether two filters ask for the same list. */
export function sameList(one: ReaderFilter | undefined, other: ReaderFilter | undefined): boolean {
  return (
    one?.view === other?.view &&
    one?.feedId === other?.feedId &&
    one?.tag === other?.tag &&
    one?.q === other?.q
  );
}

/**
 * Where in `items` the article after (`by` 1) or before (`by` -1) the one open is. An article
 * archived from the inbox is gone from the list: `stood` are the rows of that list when it was
 * last in it, and the rows around it then, of which any may be gone too, say where it was.
 * With no such rows the next is the first.
 */
export function neighbourAt(
  items: readonly Row[],
  openId: string | undefined,
  stood: readonly Row[] | undefined,
  by: 1 | -1,
): number {
  const placeOf = (id: string | undefined) => items.findIndex((item) => item.id === id);
  const at = placeOf(openId);
  if (at >= 0) return at + by;
  if (openId === undefined || !stood) return by === 1 ? 0 : -1;
  const was = stood.findIndex((row) => row.id === openId);
  const after = placeOf(stood.slice(was + 1).find((row) => placeOf(row.id) >= 0)?.id);
  const before = placeOf(stood.slice(0, was).findLast((row) => placeOf(row.id) >= 0)?.id);
  if (by === 1) return after >= 0 ? after : before + 1;
  return before >= 0 ? before : after - 1;
}
