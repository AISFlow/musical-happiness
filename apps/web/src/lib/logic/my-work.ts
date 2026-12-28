/**
 * The cards of every board of a workspace, looked at as one person's work: what a card says
 * by its own board's rules (due, done, its people, its status), the four lenses on them, and
 * the groups and orders of a lens. Days are the reader's own (`timeZone`, `today`), never the
 * device's.
 */
import { dueDateOf } from './board-insights-completion.ts';
import { weekOf } from './calendar.ts';
import { addDays, type CalendarDate } from './dates.ts';
import { doneRuleOf, isCardDone } from './filter-done.ts';
import type { Weekday } from './regional.ts';
import { foldCase } from './text.ts';
import { dueDay } from './today-reschedule.ts';
import {
  cardProperty,
  isCardTemplate,
  parseDateValue,
  type Card,
  type Container,
  type DoneRule,
  type PropertyOption,
  type PropertyTemplate,
} from './wire.ts';

export const WORK_LENSES = ['assigned', 'due', 'unassigned', 'completed'] as const;
export type WorkLens = (typeof WORK_LENSES)[number];
export const WORK_GROUPINGS = ['due', 'board', 'status'] as const;
export type WorkGrouping = (typeof WORK_GROUPINGS)[number];
export const WORK_SORTINGS = ['due', 'updated', 'board'] as const;
export type WorkSorting = (typeof WORK_SORTINGS)[number];

/** How many days from today a card is due soon. */
const SOON_DAYS = 7;

/** A board, and which of its properties say what a card of it is due, done, whose and at. */
export interface WorkBoard {
  readonly board: Container;
  readonly canEdit: boolean;
  readonly due: PropertyTemplate | undefined;
  readonly rule: DoneRule | undefined;
  /** The property the rule of done is on. */
  readonly doneBy: PropertyTemplate | undefined;
  /** The choice shown as the status: the one the rule of done is on, else the first select. */
  readonly status: PropertyTemplate | undefined;
  readonly people: readonly PropertyTemplate[];
}

export interface WorkItem {
  readonly card: Card;
  readonly on: WorkBoard;
  readonly done: boolean;
  /** The day it is due on for the reader. */
  readonly dueDay: CalendarDate | undefined;
  readonly assignees: readonly string[];
  readonly status: PropertyOption | undefined;
  /** What a search looks in, folded. */
  readonly words: string;
}

export function workBoard(board: Container, canEdit: boolean): WorkBoard {
  const properties = board.cardProperties;
  const found = doneRuleOf(board.doneWhen, properties);
  // A rule that names no option is one no card can meet.
  const rule = found?.kind === 'option' && found.optionIds.length === 0 ? undefined : found;
  const doneBy = rule && properties.find(({ id }) => id === rule.propertyId);
  return {
    board,
    canEdit,
    due: dueDateOf(properties, board.dueDatePropertyId),
    rule,
    doneBy,
    status: rule?.kind === 'option' ? doneBy : properties.find(({ type }) => type === 'select'),
    people: properties.filter(({ type }) => type === 'person' || type === 'multiPerson'),
  };
}

/** The identifiers a card's value of a choice or of people holds. */
export function idsIn(card: Card, property: PropertyTemplate | undefined): string[] {
  const value = property && cardProperty(card, property.id);
  const ids: readonly unknown[] = Array.isArray(value) ? value : [value];
  return ids.filter((id): id is string => typeof id === 'string' && id !== '');
}

/** The cards of a board as work: its templates are none. */
export function workItems(on: WorkBoard, cards: readonly Card[], timeZone: string): WorkItem[] {
  const { due, status, rule, people, board } = on;
  return cards
    .filter((card) => !isCardTemplate(card))
    .map((card) => {
      const chosen = idsIn(card, status);
      const dueOn = due && parseDateValue(cardProperty(card, due.id));
      return {
        card,
        on,
        done: rule !== undefined && isCardDone(rule, card),
        dueDay: dueOn && dueDay(dueOn, timeZone, due.deadlineTzMode),
        assignees: [...new Set(people.flatMap((property) => idsIn(card, property)))],
        status: status?.options.find(({ id }) => chosen.includes(id)),
        words: foldCase(`${card.cardKey ?? ''} ${card.title} ${board.title}`),
      };
    });
}

/** Who looks, on which day of theirs, and the days that follow from it. */
export interface WorkReader {
  readonly me: string;
  readonly today: CalendarDate;
  /** The last day of their calendar week. */
  readonly weekEnd: CalendarDate;
  /** The last day that is soon. */
  readonly soon: CalendarDate;
}

export function workReader(me: string, today: CalendarDate, weekStart: Weekday): WorkReader {
  const weekEnd = weekOf(today, weekStart).at(-1) ?? today;
  return { me, today, weekEnd, soon: addDays(today, SOON_DAYS) };
}

/**
 * When a card is due as seen from today. `week` is the rest of the reader's calendar week;
 * `past` a day gone by that a card done has nothing to be late for.
 */
export const DUE_WINDOWS = ['overdue', 'today', 'week', 'later', 'none', 'past'] as const;
export type DueWindow = (typeof DUE_WINDOWS)[number];

export function dueWindow({ dueDay, done }: WorkItem, reader: WorkReader): DueWindow {
  const { today, weekEnd } = reader;
  if (dueDay === undefined) return 'none';
  if (dueDay < today) return done ? 'past' : 'overdue';
  if (dueDay === today) return 'today';
  return dueDay <= weekEnd ? 'week' : 'later';
}

/** Whether a lens shows a card; `withDone` keeps the reader's own that are done. */
export function inLens(
  { assignees, done, dueDay, on }: WorkItem,
  lens: WorkLens,
  { me, soon }: WorkReader,
  withDone = false,
): boolean {
  switch (lens) {
    case 'assigned':
      return assignees.includes(me) && (withDone || !done);
    case 'due':
      return !done && dueDay !== undefined && dueDay <= soon;
    case 'unassigned':
      // A board without a property of people has nobody to be waiting for.
      return !done && on.people.length > 0 && assignees.length === 0;
    case 'completed':
      return done;
  }
}

/** Whether the hub of today lists the card: the reader's, open and due by tomorrow. */
export const isOnToday = (
  { assignees, done, dueDay }: WorkItem,
  { me, today }: WorkReader,
): boolean =>
  !done && assignees.includes(me) && dueDay !== undefined && dueDay <= addDays(today, 1);

export interface WorkFilter {
  /** The one board shown; all of them without. */
  readonly boardId: string | undefined;
  readonly query: string;
}

/** The items of the board chosen with every word asked for in their key, title or board's title. */
export function filterWork(items: readonly WorkItem[], { boardId, query }: WorkFilter): WorkItem[] {
  const asked = foldCase(query).split(/\s+/).filter(Boolean);
  return items.filter(
    ({ on, words }) =>
      (boardId === undefined || on.board.id === boardId) &&
      asked.every((word) => words.includes(word)),
  );
}

export interface WorkTally {
  /** What each lens shows. */
  readonly lenses: Readonly<Record<WorkLens, number>>;
  /** The reader's own that are open. */
  readonly open: number;
  readonly overdue: number;
  /** Due from today to the end of the reader's week. */
  readonly thisWeek: number;
}

/** How many cards each lens has, and how many of those open are the reader's, late, due this week. */
export function tallyWork(
  items: readonly WorkItem[],
  reader: WorkReader,
  withDone = false,
): WorkTally {
  const lenses = { assigned: 0, due: 0, unassigned: 0, completed: 0 };
  let open = 0;
  let overdue = 0;
  let thisWeek = 0;
  for (const item of items) {
    for (const lens of WORK_LENSES) if (inLens(item, lens, reader, withDone)) lenses[lens] += 1;
    if (item.done) continue;
    if (item.assignees.includes(reader.me)) open += 1;
    const window = dueWindow(item, reader);
    if (window === 'overdue') overdue += 1;
    else if (window === 'today' || window === 'week') thisWeek += 1;
  }
  return { lenses, open, overdue, thisWeek };
}
