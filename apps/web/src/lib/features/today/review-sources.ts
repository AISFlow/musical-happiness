/**
 * What a review is written from, read for one workspace.
 *
 * `ReviewBackend` names every read there is: none of them reaches a diary, and
 * none may be added that does. What spans the reader's spaces (today's list,
 * the time log) is cut to the workspace of the review before anything is
 * reckoned from it, so that a review saved in a shared journal holds nothing
 * of the reader's own space.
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
import type { GoalsApi } from '$lib/state/goal-types.ts';
import { isBackendError } from '$lib/state/problems.ts';
import { readerIn, type ReaderApi, type ReaderItem } from '$lib/state/reader-types.ts';
import type { RoutinesApi } from '$lib/state/routine-types.ts';
import type { TimeEntry, TimeTracking } from '$lib/state/time-types.ts';

import { inTurns } from './in-turns.ts';

export type ReviewBackend = Pick<
  Backend,
  'accountToday' | 'cards' | 'fsrs' | 'goals' | 'reader' | 'routines' | 'time'
>;

export interface ReviewScope {
  readonly workspace: WorkspaceInfo;
  readonly userId: string;
  /** The boards of the workspace the reader has listed. */
  readonly boards: readonly Container[];
  readonly span: ReviewSpan;
  readonly timeZone: string;
  readonly now: number;
}

/** The most that is read of each source: past it the figure says there is more. */
const LIMITS = {
  boards: 40,
  goals: 40,
  timePages: 10,
  timePerPage: 200,
  flashcards: 500,
  readerPages: 5,
  readerPerPage: 100,
} as const;
const AT_ONCE = 4;

const isRefused = (error: unknown): boolean =>
  isBackendError(error) && (error.status === 403 || error.status === 404);

async function completedOf(
  backend: ReviewBackend,
  { boards, userId, span, timeZone }: ReviewScope,
): Promise<CompletedFigures> {
  const live = boards.filter((board) => board.kind === 'board' && !board.isTemplate);
  const telling = live.filter((board) => board.doneWhen);
  const asked = telling.slice(0, LIMITS.boards);
  const read: { board: Container; cards: readonly Card[] }[] = [];
  await inTurns(asked, AT_ONCE, async (board) => {
    try {
      read.push({ board, cards: await backend.cards(board.id) });
    } catch (error) {
      // A board the reader has not joined gives them no cards: none of its cards are theirs.
      if (!isRefused(error)) throw error;
    }
  });
  return completedFigures(read, live.length - asked.length, { userId, span, timeZone });
}

async function overdueOf(
  backend: ReviewBackend,
  { workspace, span }: ReviewScope,
): Promise<OverdueFigures> {
  const { cards, hasMoreCards } = await backend.accountToday();
  const here = cards.filter((card) => card.workspace.workspaceId === workspace.id);
  return overdueFigures(here, hasMoreCards, span);
}

async function timeOf(
  time: TimeTracking,
  { workspace, span, now }: ReviewScope,
): Promise<TimeFigures> {
  const entries: TimeEntry[] = [];
  let more = true;
  for (let page = 0; more && page < LIMITS.timePages; page += 1) {
    const read = await time.listTimeEntries({
      from: span.from,
      to: span.to,
      page,
      perPage: LIMITS.timePerPage,
    });
    entries.push(...read.entries);
    more = read.entries.length === LIMITS.timePerPage && entries.length < read.summary.count;
  }
  // An entry of no space is the reader's own: it is in the review of their own space alone.
  const own = isOwnSpace(workspace);
  const here = entries.filter(
    (entry) => entry.workspaceId === workspace.id || (own && entry.workspaceId === null),
  );
  return timeFigures(here, more, span, now);
}

async function routinesOf(
  api: RoutinesApi,
  { workspace, span, timeZone }: ReviewScope,
): Promise<readonly RoutineFigure[]> {
  const { routines } = await api.list(workspace.id, { from: span.firstDay, to: span.lastDayYet });
  return routineFigures(routines, span, timeZone);
}

async function goalsOf(
  api: GoalsApi,
  { workspace, span, userId }: ReviewScope,
): Promise<readonly GoalFigure[]> {
  const { goals } = await api.list(workspace.id, {});
  const checked = goals.filter(
    ({ goal, latestCheckin }) =>
      goal.ownerUserId === userId && latestCheckin !== null && latestCheckin.createdAt >= span.from,
  );
  const found = new Map<string, GoalFigure>();
  await inTurns(checked.slice(0, LIMITS.goals), AT_ONCE, async ({ goal }) => {
    const { history } = await api.get(workspace.id, goal.id);
    const figure = goalFigure(goal.title, history, span);
    if (figure) found.set(goal.id, figure);
  });
  return checked.map(({ goal }) => found.get(goal.id)).filter((one) => one !== undefined);
}

async function flashcardsOf(
  api: FsrsApi,
  { workspace, span }: ReviewScope,
): Promise<CountedFigure> {
  const { cards, totalCount } = await api.listCards(workspace.id, { limit: LIMITS.flashcards });
  return flashcardFigures(cards, totalCount, span);
}

async function readingOf(
  api: ReaderApi,
  { workspace, span }: ReviewScope,
): Promise<ReadingFigures> {
  const items: ReaderItem[] = [];
  let cursor: string | null | undefined;
  for (let page = 0; cursor !== null && page < LIMITS.readerPages; page += 1) {
    const read = await api.items(workspace.id, {
      view: 'all',
      limit: LIMITS.readerPerPage,
      ...(cursor ? { cursor } : {}),
    });
    items.push(...read.items);
    cursor = read.nextCursor;
  }
  return readingFigures(items, cursor !== null, span);
}

/**
 * Reads every part, each on its own: one that fails takes no other with it, and `onFailed`
 * hears why. One the workspace refuses this reader is absent, as one it does not have.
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
      onFailed(error);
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
    part(() => overdueOf(backend, scope)),
    part(time && (() => timeOf(time, scope))),
    part(from(backend.routines, routinesOf)),
    part(from(backend.goals, goalsOf)),
    part(from(backend.fsrs, flashcardsOf)),
    part(from(readerIn(backend, scope.workspace), readingOf)),
  ]);
  return { completed, overdue, time: spent, routines, goals, flashcards, reading };
}
