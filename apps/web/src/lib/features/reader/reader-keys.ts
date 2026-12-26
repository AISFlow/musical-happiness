/**
 * The keys that go through the articles of the reader without a mouse: `j` and `k` to the
 * next and the previous one, `s` for its star, `e` to archive it.
 */
import { inField, isComposing, isLetterKey } from '$lib/keys.ts';
import { overlayOpen } from '$lib/layout/back.svelte.ts';
import type { ReaderItem } from '$lib/state/reader-types.ts';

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
 * What a press asks of the reader `screen`: nothing with a modifier, held down, typed into a
 * field or while an input method composes, outside the reader (nothing focused is the page
 * itself), or with something open over the page. Hangul's layout has the same keys.
 */
export function readerCommand(
  event: KeyboardEvent,
  screen: HTMLElement | undefined,
): ReaderCommand | undefined {
  if (event.defaultPrevented || event.repeat || isComposing(event)) return undefined;
  if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return undefined;
  const { target } = event;
  if (!(target instanceof Node) || inField(target)) return undefined;
  if (target !== document.body && !screen?.contains(target)) return undefined;
  const command = COMMANDS.find(([letter]) => isLetterKey(event, letter))?.[1];
  if (!command || overlayOpen() || document.querySelector(OVER_THE_PAGE)) return undefined;
  return command;
}

/**
 * Where in `items` the article after (`by` 1) or before (`by` -1) the one open is. An article
 * archived from the inbox is gone from the list: the one that took its `place` is next. With
 * neither, the next is the first.
 */
export function neighbourAt(
  items: readonly Pick<ReaderItem, 'id'>[],
  openId: string | undefined,
  place: number | undefined,
  by: 1 | -1,
): number {
  const at = items.findIndex((item) => item.id === openId);
  if (at >= 0) return at + by;
  if (openId === undefined || place === undefined) return by === 1 ? 0 : -1;
  return by === 1 ? place : place - 1;
}
