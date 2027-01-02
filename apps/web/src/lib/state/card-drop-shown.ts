/**
 * The drops a board shows before the server answers them (`card-drop.ts`): what each changed of
 * which card, so that a refused one is taken off the board alone. What other drops, answers and
 * people did to it since stays.
 *
 * The board is no witness of what the server had before it did a drop: it shows drops that may
 * be refused or done in another turn. So the versions of the cards there is word of meanwhile are
 * kept beside it, and what the undo of a drop gives back is looked up in them (`settle`).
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

import { isCardBlock, type CardMovesInput, type CardSummary } from './backend.ts';
import { withCardProperty, type CardDrop } from './board-parts.ts';
import type { BoardStore } from './board.svelte.ts';

/** A drop as it was worked out over the cards the board showed then. */
export interface PlannedCardDrop {
  /** Counts the drops as they are made, the order they are undone against. */
  turn: number;
  viewId: string;
  targetIds: string[];
  groupBy: string | undefined;
  optionId: string | undefined;
  /**
   * The places (`''` for none) its undo gives back to the moved cards and to those the server
   * numbered anew for them: where it changed them, and what they were is known (`settle`).
   */
  prevPlaces: Map<string, string>;
  /** The values of `groupBy` of the moved cards, likewise. */
  prevValues: Map<string, string>;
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
  /** The cards the server answered it with, by id, and when. */
  answered?: ReadonlyMap<string, CardSummary>;
  answeredAt?: number;
  /** What it was answered with each time before it was done again. */
  readonly before: readonly ReadonlyMap<string, CardSummary>[];
}

/** A version of a card, when there was word of it first, and whether a drop was answered with it. */
interface Version {
  card: CardSummary;
  readonly heardAt: number;
  isDropped: boolean;
}

/** What is kept of a board from the first drop made to a while after the last one is over. */
interface UnderWay {
  /**
   * The drops shown since, in the order they were shown, but for old ones (`pruneOld`). A refused
   * one is taken out; where it had been done before, it stays for its answers then (`before`).
   */
  readonly drops: Map<CardDrop, ShownDrop>;
  /** Each card in the versions there was word of since, by their `updatedAt`. */
  readonly versions: Map<string, Map<number, Version>>;
  /** When each of the drops and undos began that are not over (`keepingHistory`). */
  readonly out: Set<{ readonly since: number }>;
  readonly stopListening: () => void;
  forgetting?: ReturnType<typeof setTimeout>;
}

const underWay = new WeakMap<BoardStore, UnderWay>();

/** How long after the last answer there may be word of a change the server made before it, in ms. */
const LATE = 2000;

/**
 * Hears what changes on the board while drops of it are under way. The board itself does not take
 * a version older than the one it shows, nor keep one that another came after.
 */
function listenOn(board: BoardStore): UnderWay {
  const versions: UnderWay['versions'] = new Map();
  const stopListening = board.workspace.backend.watchContainer(board.boardId, (change) => {
    if (change.kind !== 'blocks') return;
    keepVersions(versions, change.blocks.filter(isCardBlock), true);
    settle(kept);
  });
  const kept: UnderWay = { drops: new Map(), versions, out: new Set(), stopListening };
  underWay.set(board, kept);
  return kept;
}

/**
 * Keeps the versions of `cards`. One the server told of is as it has it; one the board shows may
 * have a write of the reader over it that is not answered yet, and stands in for it until then.
 */
function keepVersions(
  versions: UnderWay['versions'],
  cards: readonly CardSummary[],
  isTold: boolean,
  isDropped = false,
): void {
  for (const card of cards) {
    const kept = versions.get(card.id) ?? new Map<number, Version>();
    const known = kept.get(card.updatedAt) ?? { card, heardAt: Date.now(), isDropped };
    if (isTold) known.card = card;
    known.isDropped ||= isDropped;
    versions.set(card.id, kept.set(card.updatedAt, known));
  }
}

/**
 * Keeps the versions the board shows, before a drop is shown over them or an answer takes their
 * place: it has some the listener did not hear, as it was read again. Of all its cards only
 * where a drop gives a place: any of them may be numbered anew for it.
 */
function keepShown(board: BoardStore, { drops, versions }: UnderWay): void {
  const plans = [...drops.values()].map(({ plan }) => plan);
  const isPlacing = plans.some(({ forwardMove }) => forwardMove.afterCardId !== undefined);
  const moved = new Set(plans.flatMap(({ targetIds }) => targetIds));
  const cards = isPlacing ? board.cards : board.cards.filter(({ id }) => moved.has(id));
  keepVersions(versions, cards, false);
}

/** A drop the board shows, and those shown after it, in their turn. */
function shownFrom(
  board: BoardStore,
  drop: CardDrop,
): { shown: ShownDrop | undefined; later: [CardDrop, ShownDrop][] } {
  const all = [...(underWay.get(board)?.drops ?? [])];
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
  return { cards: next, shown: { plan, places, groups, before: earlier?.before ?? [] } };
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
  const kept = underWay.get(board) ?? listenOn(board);
  const { cards, shown: fresh } = withDrop(board.cards, plan);
  const old = kept.drops.get(drop);
  const shown: ShownDrop = old ? { ...fresh, before: answersOf(old) } : fresh;
  // Last of them, also where it is done again after an undo.
  kept.drops.delete(drop);
  kept.drops.set(drop, shown);
  keepShown(board, kept);
  pruneOld(kept);
  if (shown.places.size + shown.groups.size > 0) board.cards = cards;
}

/**
 * Whether the board shows `drop`, not answered yet: each card it changed is where it put it, or
 * is gone or was changed again by a drop shown after it. Not while it waits its turn, nor once
 * the server sent one of them as it was without it.
 *
 * The columns read it in a `$derived`, and `underWay` is not reactive. That is safe as all that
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

/**
 * The server never did some of what a drop changed (`undone`). The next of the `later` ones to
 * change such a card took it from there: what that one leaves, when it is refused, is what the
 * card had before. One that is done again knows it by itself, one under a write of the reader
 * does not.
 */
function giveBackEarlier<T extends PropertyValue>(
  undone: ReadonlyMap<string, Change<T>>,
  later: readonly ReadonlyMap<string, Change<T>>[],
): void {
  for (const [id, { before, after, updatedAt }] of undone) {
    const next = later.find((changes) => changes.has(id))?.get(id);
    if (next?.updatedAt === updatedAt && next.before === after) next.before = before;
  }
}

/** Has the drops shown after one forget what it changed (`undone`) that the server never did. */
function forgetUndone(
  { plan: { groupBy }, places, groups }: ShownDrop,
  later: readonly [CardDrop, ShownDrop][],
): void {
  const placed = later.map(([, one]) => one.places);
  const grouped = later.flatMap(([, one]) => (one.plan.groupBy === groupBy ? [one.groups] : []));
  giveBackEarlier(places, placed);
  giveBackEarlier(groups, grouped);
}

/** All a drop was answered with, also before it was done again. */
const answersOf = ({ answered, before }: ShownDrop) => (answered ? [...before, answered] : before);

/** Whether the server answered a drop with this version of a card. */
const isOf = (drop: ShownDrop, { id, updatedAt }: CardSummary): boolean =>
  answersOf(drop).some((answer) => answer.get(id)?.updatedAt === updatedAt);

/**
 * Finds what the undo of each drop the server did gives back: the places and values it changed,
 * as the last version of the card before to give one has it. Not one that a drop made after it
 * gave, where the server did that one first: the undo of that one comes before, and gives it
 * back. It is found anew with all there is word of, as there may be more of it.
 */
function settle({ drops, versions }: UnderWay): void {
  const all = [...drops.values()].sort((one, other) => one.plan.turn - other.plan.turn);
  for (const [at, { plan, answered }] of all.entries()) {
    const later = all.slice(at + 1);
    const placeOf = (card: Card) => cardPlace(card) ?? '';
    const valueOf = (card: Card) => {
      const value = plan.groupBy ? cardProperty(card, plan.groupBy) : undefined;
      return typeof value === 'string' ? value : '';
    };
    const keep = (prev: Map<string, string>, id: string, was: string | undefined, now: string) => {
      if (was === undefined || was === now) prev.delete(id);
      else prev.set(id, was);
    };
    for (const card of answered?.values() ?? []) {
      const { id, updatedAt } = card;
      const earlier = [...(versions.get(id)?.values() ?? [])]
        .filter((version) => version.card.updatedAt < updatedAt)
        .sort((a, b) => a.card.updatedAt - b.card.updatedAt);
      const isGiven = (of: (card: Card) => string, version: Version) => {
        const before = earlier[earlier.indexOf(version) - 1];
        return !before || of(version.card) !== of(before.card);
      };
      const taken = earlier.filter((version) => !later.some((drop) => isOf(drop, version.card)));
      const valued = taken.findLast((version) => isGiven(valueOf, version));
      // Another who puts it in another column means it to be at its place there.
      const placed = taken.findLast(
        (version) => isGiven(placeOf, version) || (isGiven(valueOf, version) && !version.isDropped),
      );
      keep(plan.prevValues, id, valued && valueOf(valued.card), valueOf(card));
      if (plan.forwardMove.afterCardId === undefined) continue;
      keep(plan.prevPlaces, id, placed && placeOf(placed.card), placeOf(card));
    }
  }
}

/**
 * Forgets what is old, also while drops keep coming. A drop goes a while after its answer, where
 * none made before it is left and it was answered before all that is `out` began: `settle` asks it
 * what an earlier drop is not to give back, and finds what it gives back itself in an undo it
 * overtook. Of a card's versions go those before the last one older than all the drops left did,
 * which says what the card had before them.
 */
function pruneOld({ drops, versions, out }: UnderWay, now = Date.now()): void {
  const made = [...drops].sort(([, one], [, other]) => one.plan.turn - other.plan.turn);
  const asked = Math.min(now, ...[...out].map(({ since }) => since));
  for (const [drop, { answeredAt = now }] of made) {
    if (now - answeredAt < LATE || answeredAt >= asked) break;
    drops.delete(drop);
  }
  const answers = [...drops.values()].flatMap(answersOf);
  for (const [id, known] of versions) {
    const first = Math.min(...answers.map((answer) => answer.get(id)?.updatedAt ?? Infinity));
    const older = [...known].filter(([at, { heardAt }]) => at < first && heardAt < asked);
    const last = Math.max(...older.map(([at]) => at));
    for (const at of known.keys()) if (at < last) known.delete(at);
  }
}

/**
 * Takes a refused drop off the board, and it alone. Those shown after it were placed next to
 * where it had its cards: they are done again over what is left, as the server does them. A
 * card the server sent since is not touched, as it says itself where it is.
 */
export function takeBackDrop(board: BoardStore, refused: CardDrop): void {
  const { shown: taken, later } = shownFrom(board, refused);
  const kept = underWay.get(board);
  if (!taken || !kept) return;
  const { drops } = kept;
  keepShown(board, kept);
  forgetUndone(taken, later);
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
  const none = new Map<string, never>();
  // Refused as it was done again, it changed nothing. What it was answered with before is its own.
  const nothing = { places: none, groups: none, answered: none, answeredAt: Date.now() };
  if (taken.before.length > 0) drops.set(refused, { ...taken, ...nothing });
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
  const kept = underWay.get(board);
  if (!shown || !kept) {
    board.receiveCards(answer);
    return;
  }
  keepShown(board, kept);
  keepVersions(kept.versions, answer, true, true);
  const sent = new Map(answer.map((card) => [card.id, card]));
  shown.answered = sent;
  shown.answeredAt = Date.now();
  settle(kept);
  pruneOld(kept);
  const places = new Map(
    [...shown.places].filter(([id, was]) => (sent.get(id)?.updatedAt ?? -Infinity) < was.updatedAt),
  );
  const unnamed: ShownDrop = { ...shown, places, groups: new Map() };
  forgetUndone(unnamed, later);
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

/**
 * Keeps the versions an undo was answered with (`cards`) and what it left on the board: the news
 * of them may be late, and the board takes none older than what it shows by then.
 */
export function keepUndone(board: BoardStore, cards: readonly CardSummary[]): void {
  const kept = underWay.get(board);
  if (!kept) return;
  keepVersions(kept.versions, cards, true);
  keepShown(board, kept);
  settle(kept);
}

/**
 * Does `work`, a drop or an undo of one, and forgets nothing it may still ask for until it is over:
 * a drop may wait before it is shown, and one made after an undo may be answered long before it.
 * All is forgotten a while after the last one, unless another begins until then.
 */
export async function keepingHistory<T>(board: BoardStore, work: () => Promise<T>): Promise<T> {
  const kept = underWay.get(board) ?? listenOn(board);
  clearTimeout(kept.forgetting);
  const one = { since: Date.now() };
  kept.out.add(one);
  try {
    return await work();
  } finally {
    kept.out.delete(one);
    pruneOld(kept);
    if (kept.out.size === 0) {
      kept.forgetting = setTimeout(() => {
        kept.stopListening();
        underWay.delete(board);
      }, LATE);
    }
  }
}
