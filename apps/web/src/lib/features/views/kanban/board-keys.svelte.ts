/**
 * The keys of a board beside those that carry a card (lib/drag): the arrow keys go
 * from card to card and from column to column, and N makes a card in the column
 * the focus is in, as its "New" button does.
 *
 * They are the keys of a card or the heading of a column that has the focus
 * itself, never of a field or a button in one, nor of one that is carried: the
 * sortable has the keys then, and a card made meanwhile would open under them.
 *
 * Up and down go by the order of the column, not by what is drawn of it: a long
 * column draws only the cards near what is in sight (column-window.ts), and is
 * asked for the card the focus goes to (`wanted`) where it is none of those.
 */
import { flushSync } from 'svelte';
import { on } from 'svelte/events';

import { isComposing, isLetterKey } from '$lib/keys.ts';

const CARD = '[data-card]';
/** The heading of a column that can be dragged; another takes no focus. */
const HEADING = '[data-column-heading][tabindex]';

const headingOf = (column: Element): HTMLElement | undefined =>
  column.querySelector<HTMLElement>(HEADING) ?? undefined;
const cardsIn = (column: Element): HTMLElement[] => [...column.querySelectorAll<HTMLElement>(CARD)];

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
    if (!next) return undefined;
    const [first, ...rest] = from.matches(CARD) ? cardsIn(next) : [];
    const beside =
      first &&
      rest.reduce((best, card) => (apart(card, from) < apart(best, from) ? card : best), first);
    const target = beside ?? headingOf(next);
    if (target) return target;
  }
  return undefined;
}

export class BoardKeys {
  /** The card the focus is on its way to: its column draws it, however far it is from sight. */
  wanted = $state<string | undefined>(undefined);
  readonly #cardsOf: (optionId: string) => readonly string[];

  /** `cardsOf`: the cards of a column, in its order. */
  constructor(cardsOf: (optionId: string) => readonly string[]) {
    this.#cardsOf = cardsOf;
  }

  /** Attaches the keys to the element the columns are in. */
  readonly attach = (root: HTMLElement): (() => void) =>
    on(root, 'keydown', (event) => {
      this.#press(root, event);
    });

  #press(root: HTMLElement, event: KeyboardEvent): void {
    if (event.defaultPrevented || isComposing(event)) return;
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const from = event.target;
    if (!(from instanceof HTMLElement) || !from.matches(`${CARD}, ${HEADING}`)) return;
    if (from.hasAttribute('data-drag-carried')) return;
    const column = from.closest<HTMLElement>('[data-column]');
    if (!column) return;

    if (isLetterKey(event, 'n')) {
      const add = column.querySelector<HTMLElement>('[data-column-new]');
      if (!add) return;
      event.preventDefault();
      // A key held down is one press: the focus stays here until the card is made.
      if (!event.repeat) add.click();
      return;
    }
    let target: HTMLElement | undefined;
    if (event.key === 'ArrowUp') target = this.#alongColumn(column, from, -1);
    else if (event.key === 'ArrowDown') target = this.#alongColumn(column, from, 1);
    else if (event.key === 'ArrowLeft') target = acrossColumns(root, column, from, -1);
    else if (event.key === 'ArrowRight') target = acrossColumns(root, column, from, 1);
    else return;
    event.preventDefault();
    // At an edge: what has the focus comes into sight again.
    if (target) target.focus();
    else from.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    this.wanted = undefined;
  }

  /** The card or the heading a step up or down from `from`; undefined at an end of the column. */
  #alongColumn(column: HTMLElement, from: HTMLElement, step: -1 | 1): HTMLElement | undefined {
    const ids = this.#cardsOf(column.dataset.column ?? '');
    const isCard = from.matches(CARD);
    const at = isCard ? ids.indexOf(from.dataset.card ?? '') : -1;
    if (isCard && at === -1) return undefined;
    if (at + step === -1) return headingOf(column);
    const next = ids[at + step];
    if (next === undefined) return undefined;
    const drawn = (): HTMLElement | undefined =>
      cardsIn(column).find((card) => card.dataset.card === next);
    const there = drawn();
    if (there) return there;
    flushSync(() => {
      this.wanted = next;
    });
    return drawn();
  }
}
