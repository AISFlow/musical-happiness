/**
 * The drops a board shows before the server answers them (`card-drop.ts`): what each changed of
 * which card, so that a refused one is taken off the board alone. What other drops, answers and
 * people did to it since stays.
 */
import { placeCardsAt } from '../logic/card-places.ts';
import { manualComparator } from '../logic/sort.ts';
import {
  cardPlace,
  cardProperty,
  withCardPlace,
  type Card,
  type PropertyValue,
} from '../logic/wire.ts';

import type { CardMovesInput, CardSummary } from './backend.ts';
import { withCardProperty, type CardDrop } from './board-parts.ts';
import type { BoardStore } from './board.svelte.ts';

/** A drop as it was worked out over the cards the board showed then. */
export interface PlannedCardDrop {
  viewId: string;
  targetIds: string[];
  groupBy: string | undefined;
  optionId: string | undefined;
  /** The places of the moved cards before the drop (`''` for none), which its undo gives back. */
  prevPlaces: Map<string, string>;
  /** Their values of `groupBy`, likewise. */
  prevValues: Map<string, string>;
  /** The version of each moved card both were read from. */
  prevUpdatedAt: ReadonlyMap<string, number>;
  /** Whether its undo gives the places back. */
  needsOrderChange: boolean;
  needsGroupChange: boolean;
  forwardMove: CardMovesInput;
}

/** What a drop changed of a card before its answer, over the version of the card there was. */
interface Change<T> {
  before: T | undefined;
  readonly after: T | undefined;
  readonly updatedAt: number;
}

/** What a drop the board shows before its answer changed, by card. */
interface ShownDrop {
  readonly plan: PlannedCardDrop;
  readonly places: ReadonlyMap<string, Change<string>>;
  /** The values of the property the cards are grouped by. */
  readonly groups: ReadonlyMap<string, Change<PropertyValue>>;
  /** The server did it, and one shown before it has no answer yet. */
  answered?: boolean;
}

/** The drops each board shows, in the order they were shown, from the first with no answer yet. */
const unanswered = new WeakMap<BoardStore, Map<CardDrop, ShownDrop>>();

function unansweredOn(board: BoardStore): Map<CardDrop, ShownDrop> {
  const drops = unanswered.get(board) ?? new Map<CardDrop, ShownDrop>();
  unanswered.set(board, drops);
  return drops;
}

/** A drop the board shows, and those shown after it, in their turn. */
function shownFrom(
  board: BoardStore,
  drop: CardDrop,
): { shown: ShownDrop | undefined; later: [CardDrop, ShownDrop][] } {
  const all = [...unansweredOn(board)];
  const at = all.findIndex(([one]) => one === drop);
  return { shown: all[at]?.[1], later: at === -1 ? [] : all.slice(at + 1) };
}

/**
 * `cards` with a drop done as the server will do it: the moved cards' places,
 * right after the card the move names, those of the cards numbered anew for
 * them, and the moved cards' group. Done again, it leaves the cards the server
 * sent since it was shown (`earlier`), and what it had changed of them.
 */
function withDrop(
  cards: readonly CardSummary[],
  plan: PlannedCardDrop,
  earlier?: ShownDrop,
): { cards: CardSummary[]; shown: ShownDrop } {
  const moved = new Set(plan.targetIds);
  const { afterCardId } = plan.forwardMove;
  const orders = new Map<string, string>();
  if (afterCardId !== undefined) {
    const ordered = cards.filter((card) => !card.fields.isTemplate).sort(manualComparator);
    const others = ordered
      .filter((card) => !moved.has(card.id))
      .map((card) => ({ id: card.id, order: cardPlace(card), createdAt: card.createdAt }));
    const at = others.findIndex((card) => card.id === afterCardId) + 1;
    if (plan.targetIds.some((id, index) => ordered[at + index]?.id !== id)) {
      const placing = placeCardsAt(others, at, plan.targetIds.length);
      for (const [index, id] of plan.targetIds.entries()) {
        orders.set(id, placing.orders[index] ?? '');
      }
      for (const [id, order] of placing.renumbered) orders.set(id, order);
    }
  }
  const groupBy = plan.needsGroupChange ? plan.groupBy : undefined;
  const value = plan.optionId === '' ? undefined : plan.optionId;
  const places = new Map<string, Change<string>>();
  const groups = new Map<string, Change<PropertyValue>>();
  const next = cards.map((card) => {
    const { id, updatedAt } = card;
    const [place, group] = [earlier?.places.get(id), earlier?.groups.get(id)];
    const last = place ?? group;
    if (last && last.updatedAt !== updatedAt) {
      if (place) places.set(id, place);
      if (group) groups.set(id, group);
      return card;
    }
    const order = orders.get(id);
    if (order !== undefined) {
      places.set(id, { before: cardPlace(card), after: order || undefined, updatedAt });
    }
    const placed = order === undefined ? card : withCardPlace(card, order);
    if (groupBy === undefined || !moved.has(id)) return placed;
    groups.set(id, { before: cardProperty(card, groupBy), after: value, updatedAt });
    return { ...placed, ...withCardProperty(placed, groupBy, value) };
  });
  return { cards: next, shown: { plan, places, groups } };
}

/** Whether a card is as a drop left it: it has the value it gave, and the server sent none since. */
const isAsLeft = <T>(
  change: Change<T> | undefined,
  { updatedAt }: Card,
  value: T | undefined,
): change is Change<T> => change?.updatedAt === updatedAt && change.after === value;

/** `cards` without what a drop changed of those that still are as it left them; the same where none is. */
function withoutDrop(
  cards: readonly CardSummary[],
  { plan: { groupBy }, places, groups }: ShownDrop,
): readonly CardSummary[] {
  const back = cards.map((card) => {
    const place = places.get(card.id);
    const placed = isAsLeft(place, card, cardPlace(card))
      ? withCardPlace(card, place.before ?? '')
      : card;
    const group = groups.get(card.id);
    if (groupBy === undefined || !isAsLeft(group, card, cardProperty(card, groupBy))) return placed;
    const { [groupBy]: _left, ...others } = placed.fields.properties;
    const properties = group.before === undefined ? others : { ...others, [groupBy]: group.before };
    return { ...placed, fields: { ...placed.fields, properties } };
  });
  return back.some((card, at) => card !== cards[at]) ? back : cards;
}

/** Shows a drop before the server answers, the board's cards changed once for all it moves. */
export function showDrop(board: BoardStore, drop: CardDrop, plan: PlannedCardDrop): void {
  const { cards, shown } = withDrop(board.cards, plan);
  const drops = unansweredOn(board);
  // Last of them, also where it is done again after an undo.
  drops.delete(drop);
  drops.set(drop, shown);
  if (shown.places.size + shown.groups.size > 0) board.cards = cards;
}

/**
 * Whether the board shows `drop`, not answered yet: each card it changed is where it put it, or
 * is gone or was changed again by a drop shown after it. Not while it waits its turn, nor once
 * the server sent one of them as it was without it.
 *
 * The columns read it in a `$derived`, and `unanswered` is not reactive. That is safe as all that
 * changes the answer for a drop writes `board.cards` too, but for the end of the drop itself,
 * which its columns are told of.
 */
export function showsDrop(board: BoardStore, drop: CardDrop): boolean {
  const { shown, later } = shownFrom(board, drop);
  if (!shown) return false;
  const { groupBy } = shown.plan;
  const isThere = <T>(
    of: 'places' | 'groups',
    [id, change]: [string, Change<T>],
    valueOf: (card: Card) => T | undefined,
  ): boolean => {
    const card = board.cardsById.get(id);
    const isChanged = later.some(
      ([, one]) => one[of].has(id) && (of === 'places' || one.plan.groupBy === groupBy),
    );
    return !card || isChanged || change.after === valueOf(card);
  };
  return (
    [...shown.places].every((one) => isThere('places', one, cardPlace)) &&
    [...shown.groups].every((one) =>
      isThere('groups', one, (card) => (groupBy ? cardProperty(card, groupBy) : undefined)),
    )
  );
}

const textOf = (value: PropertyValue | undefined): string =>
  typeof value === 'string' ? value : '';

/**
 * The server never did some of what a drop changed (`undone`). The next of the `later` ones to
 * change such a card took it from there: what that one gives back, when it is refused and by its
 * undo, is what the card had before. Those after that one took the card from where it had it, and
 * one worked out over a newer version took it from where the server had it.
 */
function giveBackEarlier<T extends PropertyValue>(
  undone: ReadonlyMap<string, Change<T>>,
  later: readonly {
    changes: ReadonlyMap<string, Change<T>>;
    prev: Map<string, string>;
    prevUpdatedAt: ReadonlyMap<string, number>;
  }[],
): void {
  for (const [id, { before, after, updatedAt }] of undone) {
    const next = later.find(({ changes }) => changes.has(id))?.changes.get(id);
    if (next?.updatedAt === updatedAt && next.before === after) next.before = before;
    const plan = later.find((one) => one.prev.has(id));
    if (plan?.prevUpdatedAt.get(id) === updatedAt && plan.prev.get(id) === textOf(after)) {
      plan.prev.set(id, textOf(before));
    }
  }
}

/** Has the drops shown after one forget what it changed (`undone`) that the server never did. */
function forgetUndone(
  { plan: { groupBy }, places, groups }: ShownDrop,
  later: readonly [CardDrop, ShownDrop][],
): void {
  const placing = later.filter(([, { plan }]) => plan.forwardMove.afterCardId !== undefined);
  const grouping = later.filter(
    ([, { plan }]) => plan.needsGroupChange && plan.groupBy === groupBy,
  );
  giveBackEarlier(
    places,
    placing.map(([, { places: changes, plan }]) => ({
      changes,
      prev: plan.prevPlaces,
      prevUpdatedAt: plan.prevUpdatedAt,
    })),
  );
  giveBackEarlier(
    groups,
    grouping.map(([, { groups: changes, plan }]) => ({
      changes,
      prev: plan.prevValues,
      prevUpdatedAt: plan.prevUpdatedAt,
    })),
  );
}

/**
 * Takes a refused drop off the board, and it alone. Those shown after it were placed next to
 * where it had its cards: they are done again over what is left, as the server does them. A
 * card the server sent since is not touched, as it says itself where it is.
 */
export function takeBackDrop(board: BoardStore, refused: CardDrop): void {
  const { shown: taken, later } = shownFrom(board, refused);
  if (!taken) return;
  forgetUndone(taken, later);
  for (const [, { plan }] of later) {
    // One that left the order as the refused one had it may have changed the server's.
    plan.needsOrderChange ||= plan.forwardMove.afterCardId !== undefined;
  }
  const drops = unansweredOn(board);
  const again: [CardDrop, ShownDrop][] = [];
  let cards: readonly CardSummary[] = board.cards;
  for (const [drop, shown] of later.toReversed()) {
    if (shown.answered) continue;
    const without = withoutDrop(cards, shown);
    if (without !== cards) again.unshift([drop, shown]);
    cards = without;
  }
  cards = withoutDrop(cards, taken);
  for (const [drop, shown] of again) {
    const done = withDrop(cards, shown.plan, shown);
    drops.set(drop, done.shown);
    cards = done.cards;
  }
  drops.delete(refused);
  // Also where no card changes: `showsDrop` may answer otherwise for the drops before it.
  board.cards = [...cards];
}

/**
 * The server did a drop and answered these cards. The places it gave on the board to others are
 * taken back: the server had room there, and left them as they were. So are those it gave to
 * cards the server sent again after that answer, which the board takes no older version of.
 */
export function answerDrop(
  board: BoardStore,
  drop: CardDrop,
  answer: readonly CardSummary[],
): void {
  const { shown, later } = shownFrom(board, drop);
  if (!shown) return;
  shown.answered = true;
  const sent = new Map(answer.map(({ id, updatedAt }) => [id, updatedAt]));
  const places = new Map(
    [...shown.places].filter(([id, { updatedAt }]) => (sent.get(id) ?? -Infinity) < updatedAt),
  );
  const unnamed: ShownDrop = { plan: shown.plan, places, groups: new Map() };
  const cards = withoutDrop(board.cards, unnamed);
  forgetUndone(unnamed, later);
  if (cards !== board.cards) board.cards = [...cards];
}

/** Forgets the drops that were answered, up to the first that was not: no other asks for them. */
export function forgetAnswered(board: BoardStore): void {
  const drops = unansweredOn(board);
  for (const [drop, { answered }] of drops) {
    if (!answered) return;
    drops.delete(drop);
  }
}
