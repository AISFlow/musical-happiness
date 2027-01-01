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
  /**
   * The places of the cards before the drop (`''` for none), which its undo gives back to the
   * moved ones and to those the server numbers anew for them: of every card until it answers.
   */
  prevPlaces: Map<string, string>;
  /** The values of `groupBy` of the moved cards, likewise. */
  prevValues: Map<string, string>;
  /** The versions of the cards the places are of, and the values. */
  prevPlacedAt: Map<string, number>;
  prevUpdatedAt: Map<string, number>;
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
  const moved = new Set(plan.targetIds);
  for (const card of board.cards) {
    if (moved.has(card.id)) continue;
    plan.prevPlaces.set(card.id, cardPlace(card) ?? '');
    plan.prevPlacedAt.set(card.id, card.updatedAt);
  }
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
 * The server never did some of what a drop changed (`undone`). Those of the `later` ones up to
 * the first that moved such a card and changed it again took it from there: what they give
 * back, when they are refused and by their undo, is what the card had before.
 * Those after that one took the card from where it had it, and one worked out over a newer
 * version from where the server had it.
 */
function giveBackEarlier<T extends PropertyValue>(
  undone: ReadonlyMap<string, Change<T>>,
  later: readonly ShownDrop[],
  of: (drop: ShownDrop) => {
    changes: ReadonlyMap<string, Change<T>>;
    prev: Map<string, string>;
    prevAt: ReadonlyMap<string, number>;
  },
): void {
  for (const [id, { before, after, updatedAt }] of undone) {
    for (const drop of later) {
      const { changes, prev, prevAt } = of(drop);
      if (prevAt.get(id) === updatedAt && prev.get(id) === textOf(after)) {
        prev.set(id, textOf(before));
      }
      const next = changes.get(id);
      if (next?.updatedAt === updatedAt && next.before === after) next.before = before;
      if (next && drop.plan.targetIds.includes(id)) break;
    }
  }
}

/** Has the drops shown after one forget what it changed (`undone`) that the server never did. */
function forgetUndone(
  { plan: { groupBy }, places, groups }: ShownDrop,
  later: readonly [CardDrop, ShownDrop][],
): void {
  const drops = later.map(([, shown]) => shown);
  const grouping = drops.filter(({ plan }) => plan.needsGroupChange && plan.groupBy === groupBy);
  giveBackEarlier(places, drops, ({ places: changes, plan }) => ({
    changes,
    prev: plan.prevPlaces,
    prevAt: plan.prevPlacedAt,
  }));
  giveBackEarlier(groups, grouping, ({ groups: changes, plan }) => ({
    changes,
    prev: plan.prevValues,
    prevAt: plan.prevUpdatedAt,
  }));
}

/**
 * The places a drop gives the `cards` as it is done again (`done`) in place of those it gave
 * as it was shown, which the later ones took them from. Not of a card the server sent since:
 * the drop left it alone, or it was where the server had it.
 */
function placedAgain({ plan, places }: ShownDrop, done: ShownDrop, cards: readonly Card[]) {
  const again = new Map<string, Change<string>>();
  for (const card of cards) {
    const then = places.get(card.id);
    const updatedAt = then?.updatedAt ?? plan.prevPlacedAt.get(card.id);
    if (done.places.get(card.id) === then || card.updatedAt !== updatedAt) continue;
    const after = then ? then.after : plan.prevPlaces.get(card.id) || undefined;
    again.set(card.id, { before: cardPlace(card), after, updatedAt });
  }
  return { plan, places: again, groups: new Map<string, Change<PropertyValue>>() };
}

/**
 * The server did a drop and answered these cards. The `later` ones took each from there or from
 * a newer version, in whatever order the answers come. It is what the drop gave alone: a card
 * has the rest from others, and a later one that the server did before is not to be given back.
 */
function giveBackAnswered(
  { needsGroupChange, groupBy, targetIds, forwardMove }: PlannedCardDrop,
  answer: readonly CardSummary[],
  later: readonly [CardDrop, ShownDrop][],
): void {
  const placed = forwardMove.afterCardId !== undefined;
  const grouped = new Set(needsGroupChange ? targetIds : []);
  for (const [, { plan }] of later) {
    for (const card of answer) {
      const { id, updatedAt } = card;
      if (placed && updatedAt > (plan.prevPlacedAt.get(id) ?? Infinity)) {
        plan.prevPlaces.set(id, cardPlace(card) ?? '');
        plan.prevPlacedAt.set(id, updatedAt);
      }
      if (groupBy === undefined || groupBy !== plan.groupBy || !grouped.has(id)) continue;
      if (updatedAt > (plan.prevUpdatedAt.get(id) ?? Infinity)) {
        plan.prevValues.set(id, textOf(cardProperty(card, groupBy)));
        plan.prevUpdatedAt.set(id, updatedAt);
      }
    }
  }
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
    const after = later.slice(later.findIndex(([one]) => one === drop) + 1);
    forgetUndone(placedAgain(shown, done.shown, cards), after);
  }
  drops.delete(refused);
  // Also where no card changes: `showsDrop` may answer otherwise for the drops before it.
  board.cards = [...cards];
}

/**
 * The server did a drop and answered these cards, which the board takes in. The places the drop
 * gave on the board to others are taken back: the server had room there, and left them as they
 * were. So are those it gave to cards the server sent again after that answer, which the board
 * takes no older version of.
 */
export function answerDrop(
  board: BoardStore,
  drop: CardDrop,
  answer: readonly CardSummary[],
): void {
  const { shown, later } = shownFrom(board, drop);
  if (!shown) {
    board.receiveCards(answer);
    return;
  }
  shown.answered = true;
  const { plan } = shown;
  const sent = new Map(answer.map(({ id, updatedAt }) => [id, updatedAt]));
  const places = new Map(
    [...shown.places].filter(([id, { updatedAt }]) => (sent.get(id) ?? -Infinity) < updatedAt),
  );
  const unnamed: ShownDrop = { plan, places, groups: new Map() };
  forgetUndone(unnamed, later);
  giveBackAnswered(plan, answer, later);
  const kept = new Set([...sent.keys(), ...plan.targetIds]);
  for (const id of plan.prevPlaces.keys()) {
    if (kept.has(id)) continue;
    plan.prevPlaces.delete(id);
    plan.prevPlacedAt.delete(id);
  }
  const { cards } = board;
  const back = withoutDrop(cards, unnamed);
  if (back === cards) {
    board.receiveCards(answer);
    return;
  }
  // Put among the cards there are, which taking the answer in copies: the board's are set once
  // for both. They do not go in with the answer: one that is being written would be held as the
  // server's own version, with what its write shows, and stay so where that is refused.
  for (const [at, card] of back.entries()) cards[at] = card;
  board.receiveCards(answer);
  // It sets none where the answer has no card to show now: one is held while it is written.
  if (board.cards === cards) board.cards = [...cards];
}

/** Forgets the drops that were answered, up to the first that was not: no other asks for them. */
export function forgetAnswered(board: BoardStore): void {
  const drops = unansweredOn(board);
  for (const [drop, { answered }] of drops) {
    if (!answered) return;
    drops.delete(drop);
  }
}
