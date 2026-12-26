/**
 * What of a board asks for attention, from its cards alone: the open cards
 * that are overdue, due within three days or named to nobody, who holds how
 * many open and done cards, and how much is done. As in insights-math.ts, the
 * moment and the reader's calendar are arguments (`InsightsClock`), so a test
 * gives the same answer in every zone.
 *
 * A card is open where the board does not count it done (`completionOf`): by
 * its rule, or by its status where it has none. The headline count of the
 * overdue and the deadlines read the rule alone, as the quick filter does; on
 * a board without one they keep the cards done by their status, which
 * `doneOverdue` counts so that the difference can be said.
 */
import { cardUpdatedAt } from '$lib/logic/card-time.ts';
import {
  addDays,
  dateOfInstant,
  dateOfPoint,
  daysBetween,
  type CalendarDate,
} from '$lib/logic/dates.ts';
import {
  cardProperty,
  parseDateValue,
  type Card,
  type FilterClause,
  type PropertyTemplate,
} from '$lib/logic/wire.ts';

import {
  distributionOf,
  dueDayOf,
  NO_VALUE,
  valuesOf,
  type InsightsClock,
  type InsightsNames,
} from './insights-math.ts';

/** A card due today or at most this many days after it is due soon. */
export const DUE_SOON_DAYS = 3;

export type AttentionId = 'overdue' | 'dueSoon' | 'unassigned';

/** The token each group is marked in. */
const COLORS: Record<AttentionId, string> = {
  overdue: 'option-red',
  dueSoon: 'option-orange',
  unassigned: 'option-gray',
};

/** An open card as the lists show it. */
export interface AttentionCard {
  id: string;
  title: string;
  due: CalendarDate | undefined;
  /** Days from the reader's today to the day it is due: below zero where it is overdue. */
  daysLeft: number | undefined;
  /** The names of the people of the person property. */
  people: string[];
}

export interface AttentionGroup {
  id: AttentionId;
  color: string;
  /** Those due first come first, then those with no date, else in the board's order. */
  cards: AttentionCard[];
}

/** The open cards that ask for attention, by the date and the person property they are read by. */
export interface Attention {
  due: PropertyTemplate | undefined;
  person: PropertyTemplate | undefined;
  /** Overdue and due soon where there is a date, unassigned where there is a person property. */
  groups: AttentionGroup[];
  /** The open cards. */
  open: number;
  /** The cards in any group, each once: an overdue card may be unassigned as well. */
  flagged: number;
  /** Done cards whose day has passed, which no group holds. */
  doneOverdue: number;
}

/** The properties the attention is read by, and which cards are done where the board says. */
export interface AttentionBy {
  due: PropertyTemplate | undefined;
  person: PropertyTemplate | undefined;
  done: ((card: Card) => boolean) | undefined;
}

/** Earlier days first, no day last. */
function byDue(one: AttentionCard, other: AttentionCard): number {
  if (one.due === other.due) return 0;
  if (one.due === undefined) return 1;
  if (other.due === undefined) return -1;
  return one.due < other.due ? -1 : 1;
}

/** What of `cards` asks for attention; undefined on a board with neither a date nor a person. */
export function attentionOf(
  cards: readonly Card[],
  by: AttentionBy,
  names: InsightsNames,
  clock: InsightsClock,
): Attention | undefined {
  const { due, person, done } = by;
  if (!due && !person) return undefined;
  const today = dateOfInstant(clock.nowMs, clock.timeZone);
  const held: Record<AttentionId, AttentionCard[]> = { overdue: [], dueSoon: [], unassigned: [] };
  const flagged = new Set<string>();
  let open = 0;
  let doneOverdue = 0;
  for (const card of cards) {
    const day = due && dueDayOf(card, due.id, clock.timeZone);
    const daysLeft = day === undefined ? undefined : daysBetween(today, day);
    if (done?.(card)) {
      if (daysLeft !== undefined && daysLeft < 0) doneOverdue += 1;
      continue;
    }
    open += 1;
    const people = person ? valuesOf(card, person).map(names.person) : [];
    const shown = { id: card.id, title: card.title, due: day, daysLeft, people };
    const into: AttentionId[] = [];
    if (daysLeft !== undefined && daysLeft < 0) into.push('overdue');
    else if (daysLeft !== undefined && daysLeft <= DUE_SOON_DAYS) into.push('dueSoon');
    if (person && people.length === 0) into.push('unassigned');
    for (const id of into) held[id].push(shown);
    if (into.length > 0) flagged.add(card.id);
  }
  const ids: AttentionId[] = [
    ...(due ? (['overdue', 'dueSoon'] as const) : []),
    ...(person ? (['unassigned'] as const) : []),
  ];
  const groups = ids.map((id) => ({ id, color: COLORS[id], cards: held[id].sort(byDue) }));
  return { due, person, groups, open, flagged: flagged.size, doneOverdue };
}

// ----------------------------------------------------------- open and done

/** One person's cards (or nobody's), open and done. */
export interface LoadRow {
  key: string;
  label: string;
  open: string[];
  done: string[];
  /** The condition that narrows a view to the person's cards, where a filter can say it. */
  filter: FilterClause | undefined;
}

/** Who holds how many open and done cards. */
export interface AssigneeLoad {
  person: PropertyTemplate;
  rows: LoadRow[];
}

/** The open and done cards of each person of `person`, most open cards first and nobody's last. */
export function assigneeLoadOf(
  cards: readonly Card[],
  person: PropertyTemplate,
  done: (card: Card) => boolean,
  names: InsightsNames,
): AssigneeLoad {
  const finished = new Set(cards.filter(done).map((card) => card.id));
  const rows = distributionOf(cards, person, names).buckets.map((bucket): LoadRow => ({
    key: bucket.key,
    label: bucket.label,
    open: bucket.cardIds.filter((id) => !finished.has(id)),
    done: bucket.cardIds.filter((id) => finished.has(id)),
    filter: bucket.filter,
  }));
  rows.sort(
    (one, other) =>
      Number(one.key === NO_VALUE) - Number(other.key === NO_VALUE) ||
      other.open.length - one.open.length,
  );
  return { person, rows };
}

// -------------------------------------------------------------- throughput

/** The spans the recent completions are counted over: days, today among them. */
export const RECENT_DAYS = [7, 30] as const;

/** How much is done, and how much of it lately. */
export interface Throughput {
  total: number;
  done: number;
  recent: {
    /** The date property that says when a card was completed; none where the cards' last change is read. */
    by: PropertyTemplate | undefined;
    /** The done cards with no date in `by`, which no span counts. */
    undated: number;
    spans: { days: number; count: number }[];
  };
}

/**
 * How many of `cards` are done, and how many since lately. The day a card was
 * completed is the one it holds in `completed`, the board's own property for
 * it: the board alone decides what the days are read by, never which cards are
 * counted, and those done with no such day are said to be so (`undated`). A
 * card has no such stamp from the server: on a board without the property, the
 * day a done card was last changed is counted, a comment being a change as
 * wherever the app shows it, which is that day or a later one, and `recent.by`
 * is none so that it is named for what it is.
 */
export function throughputOf(
  cards: readonly Card[],
  done: (card: Card) => boolean,
  completed: PropertyTemplate | undefined,
  clock: InsightsClock,
): Throughput {
  const finished = cards.filter(done);
  const today = dateOfInstant(clock.nowMs, clock.timeZone);
  const days = finished.flatMap((card) => {
    if (!completed) {
      return [dateOfInstant(Math.min(cardUpdatedAt(card), clock.nowMs), clock.timeZone)];
    }
    const { from } = parseDateValue(cardProperty(card, completed.id));
    return from ? [dateOfPoint(from, clock.timeZone)] : [];
  });
  const spans = RECENT_DAYS.map((span) => {
    const first = addDays(today, 1 - span);
    return { days: span, count: days.filter((day) => day >= first && day <= today).length };
  });
  const undated = finished.length - days.length;
  return {
    total: cards.length,
    done: finished.length,
    recent: { by: completed, undated, spans },
  };
}
