/**
 * What a review is written from, read for one workspace.
 *
 * `ReviewBackend` names every read there is: none of them reaches a diary, and
 * none may be added that does. Each is asked of the workspace of the review
 * alone, but for the time log, which is one over all the reader's spaces: it is
 * read to its end and cut to the workspace, so that neither what a shared
 * review says nor what it leaves out tells how much there is of the reader's
 * own (no count of the whole log, nor that it was cut, goes any further).
 */
import {
  completedFigures,
  flashcardFigures,
  goalFigure,
  overdueFigures,
  readingFigures,
  routineFigures,
  timeFigures,
  type CompletedFigures,
  type CountedFigure,
  type GoalFigure,
  type GoalFigures,
  type OverdueFigures,
  type ReadingFigures,
  type ReviewFigures,
  type ReviewPart,
  type RoutineFigure,
  type TimeFigures,
} from '$lib/logic/weekly-review-figures.ts';
import type { ReviewSpan } from '$lib/logic/weekly-review-period.ts';
import type { Card, Container } from '$lib/logic/wire.ts';
import { isOwnSpace, type Backend, type WorkspaceInfo } from '$lib/state/backend.ts';
import type { FsrsApi } from '$lib/state/fsrs-types.ts';
import type { GoalCheckin, GoalsApi } from '$lib/state/goal-types.ts';
import { isBackendError } from '$lib/state/problems.ts';
import { readerIn, type ReaderApi, type ReaderItem } from '$lib/state/reader-types.ts';
import type { RoutinesApi } from '$lib/state/routine-types.ts';
import type { TimeEntry, TimeTracking } from '$lib/state/time-types.ts';

import { inTurns } from './in-turns.ts';

export type ReviewBackend = Pick<
  Backend,
  'cards' | 'fsrs' | 'goals' | 'reader' | 'routines' | 'time' | 'workspaceToday'
>;

export interface ReviewScope {
  readonly workspace: WorkspaceInfo;
  readonly userId: string;
  /** The boards of the workspace the reader has listed. */
  readonly boards: readonly Container[];
  readonly span: ReviewSpan;
  readonly timeZone: string;
  readonly now: number;
  /** Nobody waits for the review any more: what is not asked for yet is not asked. */
  readonly signal: AbortSignal;
}

/**
 * The most that is read of each source: past it the figure says there is more, but for time,
 * of which there is then none (`timeOf`). A board is read whole, so that one past `cards` is
 * the last.
 */
const LIMITS = {
  boards: 40,
  cards: 10_000,
  goals: 40,
  checkinPages: 10,
  timePages: 200,
  timePerPage: 200,
  flashcards: 500,
  readerPages: 5,
  readerPerPage: 100,
} as const;
const AT_ONCE = 4;
/** Fewer: each of them may hold thousands of cards. */
const BOARDS_AT_ONCE = 2;

const isRefused = (error: unknown): boolean =>
  isBackendError(error) && (error.status === 403 || error.status === 404);

async function completedOf(
  backend: ReviewBackend,
  { boards, userId, span, timeZone, signal }: ReviewScope,
): Promise<CompletedFigures> {
  const live = boards.filter((board) => board.kind === 'board' && !board.isTemplate);
  const telling = live.filter((board) => board.doneWhen);
  const read: { board: Container; cards: readonly Card[] }[] = [];
  let boardsRead = 0;
  let cardsRead = 0;
  await inTurns(telling.slice(0, LIMITS.boards), BOARDS_AT_ONCE, async (board) => {
    signal.throwIfAborted();
    if (cardsRead >= LIMITS.cards) return;
    boardsRead += 1;
    try {
      const cards = await backend.cards(board.id);
      cardsRead += cards.length;
      read.push({ board, cards });
    } catch (error) {
      // A board the reader has not joined gives them no cards: none of its cards are theirs.
      if (!isRefused(error)) throw error;
    }
  });
  const left = {
    boardsLeftOut: live.length - telling.length,
    boardsUnread: telling.length - boardsRead,
  };
  return completedFigures(read, left, { userId, span, timeZone });
}

async function overdueOf(
  backend: ReviewBackend,
  { workspace, span }: ReviewScope,
): Promise<OverdueFigures> {
  const { cards, hasMoreCards } = await backend.workspaceToday(workspace.id);
  return overdueFigures(cards, hasMoreCards, span);
}

/**
 * The time of the workspace, from the whole log of the period. One that does not end within
 * the limit is as good as not read: a part of the hours would depend on the reader's others.
 */
async function timeOf(
  time: TimeTracking,
  { workspace, span, now, signal }: ReviewScope,
): Promise<TimeFigures> {
  const own = isOwnSpace(workspace);
  // By identifier: one entry added meanwhile moves the others on to the next page.
  const here = new Map<string, TimeEntry>();
  for (let page = 0; page < LIMITS.timePages; page += 1) {
    signal.throwIfAborted();
    const { entries } = await time.listTimeEntries({
      from: span.from,
      to: span.to,
      page,
      perPage: LIMITS.timePerPage,
    });
    for (const entry of entries) {
      // An entry of no space is the reader's own: it is in the review of their own space alone.
      if (entry.workspaceId === workspace.id || (own && entry.workspaceId === null)) {
        here.set(entry.id, entry);
      }
    }
    if (entries.length < LIMITS.timePerPage) return timeFigures([...here.values()], span, now);
  }
  throw new Error('the time log of the period has no end');
}

async function routinesOf(
  api: RoutinesApi,
  { workspace, span, timeZone, signal }: ReviewScope,
): Promise<readonly RoutineFigure[]> {
  const range = { from: span.firstDay, to: span.lastDayYet };
  const { routines } = await api.list(workspace.id, range, signal);
  return routineFigures(routines, span, timeZone);
}

/**
 * The check-ins of a goal since the period began and the one before it, newest first, which
 * is what its figure is reckoned from. Undefined where they are past the limit.
 */
async function checkinsOf(
  api: GoalsApi,
  goalId: string,
  { workspace, span, signal }: ReviewScope,
): Promise<readonly GoalCheckin[] | undefined> {
  const checkins: GoalCheckin[] = [];
  let cursor: string | undefined;
  for (let page = 0; page < LIMITS.checkinPages; page += 1) {
    const read = await api.checkins(workspace.id, goalId, cursor, signal);
    checkins.push(...read.checkins);
    const isPast = read.checkins.some(({ createdAt }) => createdAt < span.from);
    if (isPast || read.nextCursor === null) return checkins;
    cursor = read.nextCursor;
  }
  return undefined;
}

async function goalsOf(api: GoalsApi, scope: ReviewScope): Promise<GoalFigures> {
  const { workspace, span, userId, signal } = scope;
  const { goals } = await api.list(workspace.id, {}, signal);
  const checked = goals.filter(
    ({ goal, latestCheckin }) =>
      goal.ownerUserId === userId && latestCheckin !== null && latestCheckin.createdAt >= span.from,
  );
  const asked = checked.slice(0, LIMITS.goals);
  const found = new Map<string, GoalFigure>();
  let leftOut = checked.length - asked.length;
  await inTurns(asked, AT_ONCE, async ({ goal }) => {
    try {
      const checkins = await checkinsOf(api, goal.id, scope);
      const figure = checkins && goalFigure(goal.title, checkins, span);
      if (figure) found.set(goal.id, figure);
      else if (!checkins) leftOut += 1;
    } catch (error) {
      // Deleted since the goals were listed.
      if (!isRefused(error)) throw error;
    }
  });
  return {
    goals: asked.map(({ goal }) => found.get(goal.id)).filter((one) => one !== undefined),
    leftOut,
  };
}

async function flashcardsOf(
  api: FsrsApi,
  { workspace, span, signal }: ReviewScope,
): Promise<CountedFigure> {
  const limit = LIMITS.flashcards;
  const { cards, totalCount } = await api.listCards(workspace.id, { limit }, signal);
  return flashcardFigures(cards, totalCount, span);
}

async function readingOf(
  api: ReaderApi,
  { workspace, span, signal }: ReviewScope,
): Promise<ReadingFigures> {
  const items: ReaderItem[] = [];
  let cursor: string | null | undefined;
  for (let page = 0; cursor !== null && page < LIMITS.readerPages; page += 1) {
    const query = {
      view: 'all',
      limit: LIMITS.readerPerPage,
      ...(cursor ? { cursor } : {}),
    } as const;
    const read = await api.items(workspace.id, query, signal);
    items.push(...read.items);
    cursor = read.nextCursor;
  }
  return readingFigures(items, cursor !== null, span);
}

/**
 * Reads every part, each on its own: one that fails takes no other with it, and `onFailed`
 * hears why. One the workspace refuses this reader is absent, as one it does not have. What
 * it answers once `scope.signal` is aborted is of no use.
 */
export async function readReview(
  backend: ReviewBackend,
  scope: ReviewScope,
  onFailed: (error: unknown) => void,
): Promise<ReviewFigures> {
  const part = async <T>(read: (() => Promise<T>) | undefined): Promise<ReviewPart<T>> => {
    if (!read) return { status: 'absent' };
    try {
      return { status: 'ready', value: await read() };
    } catch (error) {
      if (isRefused(error)) return { status: 'absent' };
      if (!scope.signal.aborted) onFailed(error);
      return { status: 'failed' };
    }
  };
  /** A part whose code is fetched on first use; a guest may not read these. */
  const guest = scope.workspace.role === 'guest';
  const from = <Api, T>(
    load: (() => Promise<Api>) | undefined,
    read: (api: Api, scope: ReviewScope) => Promise<T>,
  ): (() => Promise<T>) | undefined =>
    load && !guest ? async () => read(await load(), scope) : undefined;

  const { time } = backend;
  const [completed, overdue, spent, routines, goals, flashcards, reading] = await Promise.all([
    part(() => completedOf(backend, scope)),
    // Today's list of a workspace is refused to its guests.
    part(guest ? undefined : () => overdueOf(backend, scope)),
    part(time && (() => timeOf(time, scope))),
    part(from(backend.routines, routinesOf)),
    part(from(backend.goals, goalsOf)),
    part(from(backend.fsrs, flashcardsOf)),
    part(from(readerIn(backend, scope.workspace), readingOf)),
  ]);
  return { completed, overdue, time: spent, routines, goals, flashcards, reading };
}
