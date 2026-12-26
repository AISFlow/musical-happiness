/**
 * The figures of a review, reckoned from what the workspace answers for the
 * reader: what they completed and what is overdue, their hours, their
 * routines, their goals, and what they learned and read.
 *
 * The server keeps no log of some of these, so each figure is what can be
 * told, and says where it is less than the whole: `more` where a list was cut
 * at its limit, `boardsUnread` and `leftOut` where some were not read at all,
 * `undated` where a card's completion is only as old as its last change.
 */
import { completionDateOf } from './board-insights-completion.ts';
import { dateOfInstant, daysBetween, daysOf, type CalendarDate } from './dates.ts';
import type { CheckinStatus } from './goal-wire.ts';
import { isDoneValue } from './recurrence.ts';
import { isDone, type DayValue, type RoutineKindWord } from './routine-days.ts';
import { msInRange, TIME_ENTRY_KINDS, type TimeEntryKind } from './time.ts';
import { isWithin, type ReviewSpan } from './weekly-review-period.ts';
import { cardProperty, isCardTemplate, parseDateValue, type Card, type Container } from './wire.ts';

/** How many names a list of the review gives; the count beside it is of all. */
export const NAMED = 10;

export interface NamedCard {
  readonly title: string;
  readonly board: string;
  readonly day: CalendarDate;
}

export interface CompletedFigures {
  readonly count: number;
  readonly cards: readonly NamedCard[];
  /** Cards dated by their last change, having no date of completion. */
  readonly undated: number;
  /** Boards that do not say which of their cards are done. */
  readonly boardsLeftOut: number;
  /** Boards that say so, but were past the most that is read. */
  readonly boardsUnread: number;
}

/** Whether `card` is given to `userId`, as today's list reckons it: by any property of people. */
function isAssigned(board: Container, card: Card, userId: string): boolean {
  return board.cardProperties
    .filter(({ type }) => type === 'person' || type === 'multiPerson')
    .some(({ id }) => {
      const value = cardProperty(card, id);
      return Array.isArray(value) ? value.some((one) => one === userId) : value === userId;
    });
}

export function completedFigures(
  boards: readonly { readonly board: Container; readonly cards: readonly Card[] }[],
  { boardsLeftOut, boardsUnread }: Pick<CompletedFigures, 'boardsLeftOut' | 'boardsUnread'>,
  { userId, span, timeZone }: { userId: string; span: ReviewSpan; timeZone: string },
): CompletedFigures {
  const found = boards.flatMap(({ board, cards }) => {
    const rule = board.doneWhen;
    if (!rule) return [];
    const dated = completionDateOf(board.cardProperties, board.dueDatePropertyId);
    return cards
      .filter(
        (card) =>
          !isCardTemplate(card) &&
          isDoneValue(rule, cardProperty(card, rule.propertyId)) &&
          isAssigned(board, card, userId),
      )
      .map((card) => {
        const said = dated && daysOf(parseDateValue(cardProperty(card, dated.id)), timeZone)?.last;
        const day = said ?? dateOfInstant(card.updatedAt, timeZone);
        return { title: card.title, board: board.title, day, undated: said === undefined };
      })
      .filter(({ day }) => day >= span.firstDay && day <= span.lastDay);
  });
  const newestFirst = found.toSorted((a, b) => (a.day < b.day ? 1 : a.day > b.day ? -1 : 0));
  return {
    count: found.length,
    cards: newestFirst.slice(0, NAMED).map(({ title, board, day }) => ({ title, board, day })),
    undated: found.filter(({ undated }) => undated).length,
    boardsLeftOut,
    boardsUnread,
  };
}

export interface OverdueFigures {
  readonly count: number;
  readonly more: boolean;
  readonly cards: readonly NamedCard[];
}

/**
 * The cards still open that were due by the end of the period and before today. The list is
 * by when they are due: cut (`isCut`) after one that is not among them, it lacks none of them.
 */
export function overdueFigures(
  cards: readonly {
    readonly title: string;
    readonly boardTitle: string;
    readonly dueDate: string;
    readonly overdueDays: number;
  }[],
  isCut: boolean,
  span: ReviewSpan,
): OverdueFigures {
  const late = cards.filter((card) => card.overdueDays > 0 && card.dueDate <= span.lastDay);
  return {
    count: late.length,
    more: isCut && late.length === cards.length,
    cards: late
      .toSorted((a, b) => b.overdueDays - a.overdueDays)
      .slice(0, NAMED)
      .map((card) => ({
        title: card.title,
        board: card.boardTitle,
        day: card.dueDate as CalendarDate,
      })),
  };
}

export interface TimeFigures {
  readonly totalMs: number;
  readonly kinds: readonly { readonly kind: TimeEntryKind; readonly ms: number }[];
  readonly targets: readonly { readonly title: string; readonly ms: number }[];
}

/** Hours by kind and by what they went to; a timer that runs counts up to `now`. */
export function timeFigures(
  entries: readonly {
    readonly kind: TimeEntryKind;
    readonly targetTitle: string | null;
    readonly startedAt: number;
    readonly endedAt: number | null;
  }[],
  span: ReviewSpan,
  now: number,
): TimeFigures {
  const spent = entries
    .map((entry) => ({ entry, ms: msInRange(entry, now, span) }))
    .filter(({ ms }) => ms > 0);
  const sumOf = (some: typeof spent): number => some.reduce((sum, { ms }) => sum + ms, 0);
  const titles = [...new Set(spent.map(({ entry }) => entry.targetTitle ?? ''))].filter(
    (title) => title.trim() !== '',
  );
  const longestFirst = (a: { ms: number }, b: { ms: number }): number => b.ms - a.ms;
  return {
    totalMs: sumOf(spent),
    kinds: TIME_ENTRY_KINDS.map((kind) => ({
      kind,
      ms: sumOf(spent.filter(({ entry }) => entry.kind === kind)),
    }))
      .filter(({ ms }) => ms > 0)
      .toSorted(longestFirst),
    targets: titles
      .map((title) => ({
        title,
        ms: sumOf(spent.filter(({ entry }) => entry.targetTitle === title)),
      }))
      .toSorted(longestFirst)
      .slice(0, NAMED),
  };
}

export interface RoutineFigure {
  readonly title: string;
  readonly doneDays: number;
  readonly targetDays: number;
  readonly percent: number;
  /** Weeks in a row its target was met, up to this one. */
  readonly streakWeeks: number;
}

/**
 * How often each routine was done, of the days its weekly target asks for in the part of the
 * period that has come since it was made: three days in, a daily routine asks for three.
 */
export function routineFigures(
  routines: readonly {
    readonly title: string;
    readonly kind: RoutineKindWord;
    readonly targetValue: number;
    readonly targetDaysPerWeek: number;
    readonly createdAt: number;
    readonly archivedAt?: number | null;
    readonly logs: readonly DayValue[];
    readonly currentWeeklyStreak: number;
  }[],
  span: ReviewSpan,
  timeZone: string,
): readonly RoutineFigure[] {
  return routines
    .filter((routine) => typeof routine.archivedAt !== 'number')
    .flatMap((routine) => {
      const made = dateOfInstant(routine.createdAt, timeZone);
      const done = routine.logs
        .filter(({ date }) => date >= span.firstDay && date <= span.lastDayYet)
        .filter(({ value }) => isDone(routine.kind, routine.targetValue, value));
      // Days before it was made count where it was filled in for them.
      const first = done.reduce(
        (day, { date }) => (date < day ? (date as CalendarDate) : day),
        made > span.firstDay ? made : span.firstDay,
      );
      const days = daysBetween(first, span.lastDayYet) + 1;
      if (days <= 0) return [];
      const targetDays = Math.max(1, Math.round((routine.targetDaysPerWeek * days) / 7));
      return [
        {
          title: routine.title,
          doneDays: done.length,
          targetDays,
          percent: Math.min(100, Math.round((done.length / targetDays) * 100)),
          streakWeeks: routine.currentWeeklyStreak,
        },
      ];
    });
}

export interface GoalFigure {
  readonly title: string;
  readonly status: CheckinStatus;
  readonly percent: number;
  /** Points gained since the check-in before the period; undefined without one before it. */
  readonly gained: number | undefined;
  readonly checkins: number;
}

export interface GoalFigures {
  readonly goals: readonly GoalFigure[];
  /** Goals with check-ins in the period, or since, that were past the most that is read. */
  readonly leftOut: number;
}

/** A goal's check-ins of the period; undefined for one that had none in it. */
export function goalFigure(
  title: string,
  history: readonly {
    readonly createdAt: number;
    readonly progressPercent: number;
    readonly status: CheckinStatus;
  }[],
  span: ReviewSpan,
): GoalFigure | undefined {
  const ordered = history.toSorted((a, b) => a.createdAt - b.createdAt);
  const posted = ordered.filter((point) => isWithin(point.createdAt, span));
  const last = posted.at(-1);
  if (!last) return undefined;
  const before = ordered.findLast((point) => point.createdAt < span.from);
  return {
    title,
    status: last.status,
    percent: Math.round(last.progressPercent),
    gained: before && Math.round(last.progressPercent - before.progressPercent),
    checkins: posted.length,
  };
}

export interface CountedFigure {
  readonly count: number;
  readonly more: boolean;
}

/**
 * The flashcards last reviewed in the period. A card keeps its last review alone, so one
 * reviewed again since is not in the figure of an earlier period.
 */
export function flashcardFigures(
  cards: readonly { readonly lastReviewAt: number | null }[],
  totalCount: number,
  span: ReviewSpan,
): CountedFigure {
  return {
    count: cards.filter(({ lastReviewAt }) => lastReviewAt !== null && isWithin(lastReviewAt, span))
      .length,
    more: totalCount > cards.length,
  };
}

export interface ReadingFigures extends CountedFigure {
  readonly titles: readonly string[];
}

/** The articles marked read whose last change, the marking or a later one, is in the period. */
export function readingFigures(
  items: readonly {
    readonly title: string;
    readonly isRead: boolean;
    readonly updatedAt: number;
  }[],
  more: boolean,
  span: ReviewSpan,
): ReadingFigures {
  const read = items.filter((item) => item.isRead && isWithin(item.updatedAt, span));
  return {
    count: read.length,
    more,
    titles: read
      .toSorted((a, b) => b.updatedAt - a.updatedAt)
      .slice(0, NAMED)
      .map(({ title }) => title),
  };
}

/**
 * One part of the review as it was read: its figures, `absent` where the workspace has none
 * for this reader, `failed` where they could not be read, which the review then says.
 */
export type ReviewPart<T> =
  | { readonly status: 'ready'; readonly value: T }
  | { readonly status: 'absent' }
  | { readonly status: 'failed' };

export interface ReviewFigures {
  readonly completed: ReviewPart<CompletedFigures>;
  readonly overdue: ReviewPart<OverdueFigures>;
  readonly time: ReviewPart<TimeFigures>;
  readonly routines: ReviewPart<readonly RoutineFigure[]>;
  readonly goals: ReviewPart<GoalFigures>;
  readonly flashcards: ReviewPart<CountedFigure>;
  readonly reading: ReviewPart<ReadingFigures>;
}
