/**
 * The keys of a board beside those that carry a card (lib/drag): the arrow keys go
 * from card to card and from column to column, and N makes a card in the column
 * the focus is in, as its "New" button does.
 *
 * They are the keys of a card or the heading of a column that has the focus
 * itself, never of a field or a button in one. While a card is carried the arrow
 * keys carry it: the sortable takes them first.
 */
import { on } from 'svelte/events';

import { isComposing, isLetterKey } from '$lib/keys.ts';

const CARD = '[data-card]';
/** The heading of a column that can be dragged; another takes no focus. */
const HEADING = '[data-column-heading][tabindex]';

/** Where a card stands among all of its column, from 1: a long column draws only some. */
function positionOf(card: Element): number {
  return Number(card.closest('[role="listitem"]')?.getAttribute('aria-posinset'));
}

const cardsIn = (column: Element): HTMLElement[] => [...column.querySelectorAll<HTMLElement>(CARD)];

/** The card or the heading a step up or down from `from`; undefined where there is none drawn. */
function alongColumn(column: Element, from: HTMLElement, step: -1 | 1): HTMLElement | undefined {
  const cards = cardsIn(column);
  if (!from.matches(CARD)) return step === 1 ? cards[0] : undefined;
  const wanted = positionOf(from) + step;
  if (wanted === 0) return column.querySelector<HTMLElement>(HEADING) ?? undefined;
  return cards.find((card) => positionOf(card) === wanted);
}

/** How far apart the middles of two elements are, from top to bottom. */
function apart(one: Element, other: Element): number {
  const [first, second] = [one.getBoundingClientRect(), other.getBoundingClientRect()];
  return Math.abs(first.top + first.height / 2 - (second.top + second.height / 2));
}

/**
 * What takes the focus in the columns a step to the side, the nearest first: from a
 * heading the heading, from a card the card beside it, or the heading of a column
 * without cards.
 */
function acrossColumns(
  root: Element,
  column: Element,
  from: HTMLElement,
  step: -1 | 1,
): HTMLElement | undefined {
  const columns = [...root.querySelectorAll('[data-column]')];
  for (let at = columns.indexOf(column) + step; columns[at]; at += step) {
    const next = columns[at];
    const heading = next?.querySelector<HTMLElement>(HEADING);
    const cards = next && from.matches(CARD) ? cardsIn(next) : [];
    const [first, ...rest] = cards;
    const beside =
      first &&
      rest.reduce((best, card) => (apart(card, from) < apart(best, from) ? card : best), first);
    const target = beside ?? heading;
    if (target) return target;
  }
  return undefined;
}

/** Attaches the keys to the element the columns are in. */
export function boardKeys(root: HTMLElement): () => void {
  return on(root, 'keydown', (event) => {
    if (event.defaultPrevented || isComposing(event)) return;
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const from = event.target;
    if (!(from instanceof HTMLElement) || !from.matches(`${CARD}, ${HEADING}`)) return;
    const column = from.closest('[data-column]');
    if (!column) return;

    if (isLetterKey(event, 'n')) {
      const add = column.querySelector<HTMLElement>('[data-column-new]');
      if (!add) return;
      event.preventDefault();
      add.click();
      return;
    }
    let target: HTMLElement | undefined;
    if (event.key === 'ArrowUp') target = alongColumn(column, from, -1);
    else if (event.key === 'ArrowDown') target = alongColumn(column, from, 1);
    else if (event.key === 'ArrowLeft') target = acrossColumns(root, column, from, -1);
    else if (event.key === 'ArrowRight') target = acrossColumns(root, column, from, 1);
    else return;
    event.preventDefault();
    // At an edge, or beside a card not drawn yet: what has the focus comes into sight again.
    if (target) target.focus();
    else from.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  });
}
