/**
 * What a review is read from, and where it says it is less than the whole: the
 * reads of the workspace alone, however much the reader has in their own space,
 * each ended at its limit and told apart, and none begun once nobody waits.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { readReview, type ReviewScope } from '$lib/features/today/review-sources.ts';
import { reviewWords } from '$lib/features/today/review-words.ts';
import { dateOfInstant } from '$lib/logic/dates.ts';
import { reviewMarkdown } from '$lib/logic/weekly-review-markdown.ts';
import { reviewSpan } from '$lib/logic/weekly-review-period.ts';
import { BackendError, isOwnSpace, type TodayCardItem } from '$lib/state/backend.ts';
import type { GoalCheckin, GoalsApi, GoalView } from '$lib/state/goal-types.ts';

import { STATUS } from '../../state/support.ts';
import { makeToday, MINUTE, NOON_IN_SEOUL, stopClock, type TodayMade } from './support.ts';

const SEOUL = 'Asia/Seoul';
const DAY = 24 * 60 * MINUTE;
const FRIDAY = NOON_IN_SEOUL - 2 * DAY;

beforeEach(() => {
  localStorage.clear();
  stopClock({ now: FRIDAY });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const scopeOf = ({ workspace }: TodayMade, changes: Partial<ReviewScope> = {}): ReviewScope => {
  if (!workspace.info || !workspace.me) throw new Error('no workspace is open');
  return {
    workspace: workspace.info,
    userId: workspace.me.id,
    boards: workspace.containers,
    span: reviewSpan('thisWeek', dateOfInstant(FRIDAY, SEOUL), SEOUL, 1),
    timeZone: SEOUL,
    now: FRIDAY,
    signal: new AbortController().signal,
    ...changes,
  };
};

/** The review of `made`, as it is read, and as it is written. */
async function review(made: TodayMade, changes: Partial<ReviewScope> = {}) {
  const failures: unknown[] = [];
  const figures = await readReview(made.backend, scopeOf(made, changes), (error) => {
    failures.push(error);
  });
  return { figures, failures, markdown: reviewMarkdown(figures, reviewWords('en')) };
}

/** Logs an hour, or `minutes`, from `at` on; of no space unless `target` says which. */
const log = ({ backend }: TodayMade, at: number, minutes = 60, target: object = {}) =>
  backend.time.createTimeEntry({
    kind: 'work',
    startedAt: at,
    endedAt: at + minutes * MINUTE,
    ...target,
  });

describe('a review of a shared workspace', () => {
  it('is the same to the letter whatever the reader’s own space holds', async () => {
    const made = await makeToday();
    const { backend, workspace, workspaceId, boardId } = made;
    await made.addCard('Email', '2026-12-22');
    await made.addCard('Report', '2026-12-23');
    const here = { workspaceId, containerId: boardId };
    await log(made, FRIDAY - 3 * DAY, 90, here);
    const before = await review(made);
    expect(before.markdown).toContain('Overdue: 2\n');
    expect(before.markdown).toContain('Total: 1h 30m\n');

    // More than any list gives at once, due before what is overdue here and after it, and
    // logged on both sides of the hours here.
    const own = workspace.workspaces.find(isOwnSpace);
    if (!own) throw new Error('the seed has no space of the reader’s own');
    const [theirs] = (await backend.accountToday()).cards;
    if (!theirs) throw new Error('nothing is due');
    const personal = Array.from({ length: 120 }, (_, at): TodayCardItem => ({
      ...theirs,
      workspace: { ...theirs.workspace, workspaceId: own.id, isPersonal: true },
      cardId: `own-${at}`,
      title: 'Of my own',
      dueDate: at % 2 ? '2026-12-01' : '2026-12-24',
      overdueDays: at % 2 ? 24 : 1,
    }));
    const today = backend.accountToday.bind(backend);
    const account = vi.spyOn(backend, 'accountToday').mockImplementation(async () => ({
      ...(await today()),
      cards: personal.slice(0, 100),
      hasMoreCards: true,
    }));
    for (let at = 0; at < 2_100; at += 1) {
      const target = at % 2 ? {} : { workspaceId: own.id };
      await log(made, FRIDAY - (at < 1_050 ? 2 : 4) * DAY + at * 1000, 1, target);
    }
    const after = await review(made);
    expect(after.failures).toEqual([]);
    expect(after.markdown).toBe(before.markdown);
    expect(account).not.toHaveBeenCalled();
  });

  it('has the hours that are behind two thousand of the reader’s own', async () => {
    const made = await makeToday();
    const { workspaceId, boardId } = made;
    await log(made, FRIDAY - 4 * DAY, 90, { workspaceId, containerId: boardId });
    for (let at = 0; at < 2_050; at += 1) await log(made, FRIDAY - 2 * DAY + at * 1000, 1);
    const { figures } = await review(made);
    expect(figures.time).toMatchObject({ status: 'ready', value: { totalMs: 90 * MINUTE } });
  });

  it('has no hours rather than a part of them where the log has no end', async () => {
    const made = await makeToday();
    const { backend, workspaceId, boardId } = made;
    await log(made, FRIDAY - 3 * DAY, 90, { workspaceId, containerId: boardId });
    const { entries, summary } = await backend.time.listTimeEntries({});
    const page = Array.from({ length: 200 }, () => entries)
      .flat()
      .slice(0, 200);
    vi.spyOn(backend.time, 'listTimeEntries').mockResolvedValue({ entries: page, summary });
    const { figures, markdown } = await review(made);
    expect(figures.time).toEqual({ status: 'failed' });
    expect(markdown).not.toMatch(/Total|\d\+/);
  });

  it('counts an entry once that a new one moved to the next page', async () => {
    const made = await makeToday();
    const { backend, workspaceId, boardId } = made;
    const here = { workspaceId, containerId: boardId };
    for (let at = 0; at < 250; at += 1) await log(made, FRIDAY - 3 * DAY + at * 1000, 1, here);
    const listing = backend.time.listTimeEntries.bind(backend.time);
    vi.spyOn(backend.time, 'listTimeEntries').mockImplementation(async (query = {}) => {
      if (query.page === 1) await log(made, FRIDAY - DAY, 1);
      return listing(query);
    });
    const { figures } = await review(made);
    expect(figures.time).toMatchObject({ value: { totalMs: 250 * MINUTE } });
  });

  it('has nothing overdue to tell a guest, whom today’s list is refused', async () => {
    const made = await makeToday();
    await made.addCard('Email', '2026-12-22');
    const asked = vi.spyOn(made.backend, 'workspaceToday').mockRejectedValue(new BackendError(404));
    const { workspace } = scopeOf(made);
    const guest = await review(made, { workspace: { ...workspace, role: 'guest' } });
    expect(asked).not.toHaveBeenCalled();
    expect(guest.figures.overdue).toEqual({ status: 'absent' });
    expect((await review(made)).figures.overdue).toEqual({ status: 'absent' });
    expect(guest.failures).toEqual([]);
  });
});

describe('what a review leaves out', () => {
  it('tells boards that were not read from boards that do not say what done is', async () => {
    const made = await makeToday();
    await made.addCard('Paper', '2026-12-24', {
      [STATUS]: 'done',
      finished: { from: '2026-12-23' },
    });
    const { boards } = scopeOf(made);
    const board = boards.find(({ id }) => id === made.boardId);
    if (!board) throw new Error('the board is not listed');
    const many = Array.from({ length: 45 }, () => board);
    const cards = await made.backend.cards(made.boardId);
    const reading = vi.spyOn(made.backend, 'cards').mockResolvedValue(cards);
    const silent = { ...board, doneWhen: null };
    const { figures, markdown } = await review(made, { boards: [...many, silent, silent] });
    expect(reading).toHaveBeenCalledTimes(40);
    expect(figures.completed).toMatchObject({ value: { boardsLeftOut: 2, boardsUnread: 5 } });
    expect(markdown).toContain("don't say which cards are done: 2");
    expect(markdown).toContain('too many cards to look through: 5');
  });

  it('begins no board once it has read enough cards', async () => {
    const made = await makeToday();
    const card = await made.addCard('Paper', '2026-12-24');
    const board = scopeOf(made).boards.find(({ id }) => id === made.boardId);
    if (!board) throw new Error('the board is not listed');
    const reading = vi
      .spyOn(made.backend, 'cards')
      .mockResolvedValue(Array.from({ length: 4_000 }, () => card));
    const { figures } = await review(made, { boards: Array.from({ length: 12 }, () => board) });
    const read = reading.mock.calls.length;
    expect(read).toBeLessThan(6);
    expect(figures.completed).toMatchObject({ value: { boardsUnread: 12 - read } });
  });

  it('gives flashcards no number where none was found in a part of them', async () => {
    const made = await makeToday();
    const fsrs = await made.backend.fsrs();
    const list = await fsrs.listCards(made.workspaceId, {});
    vi.spyOn(fsrs, 'listCards').mockResolvedValue({ ...list, cards: [], totalCount: 900 });
    const { markdown } = await review(made);
    expect(markdown).toContain('Flashcards: not counted');
    expect(markdown).not.toContain('0+');
  });
});

describe('the goals of a review', () => {
  const checkin = (goalId: string, at: number, progressPercent: number): GoalCheckin => ({
    id: `${goalId}-${at}`,
    goalId,
    authorId: 'me',
    status: 'on_track',
    progressPercent,
    progressNote: '',
    blockersNote: '',
    nextFocusNote: '',
    createdAt: at,
  });

  /** Goals of the reader checked in on today, `checkins` answering for each. */
  async function withGoals(ids: readonly string[], checkins: GoalsApi['checkins']) {
    const made = await makeToday();
    const { userId } = scopeOf(made);
    const goals = ids.map((id) => ({
      goal: { id, title: `Goal ${id}`, ownerUserId: userId },
      latestCheckin: checkin(id, FRIDAY, 60),
    })) as GoalView[];
    const asked = vi.fn(checkins);
    const api = { list: () => Promise.resolve({ goals }), checkins: asked } as unknown as GoalsApi;
    Object.defineProperty(made.backend, 'goals', { value: () => Promise.resolve(api) });
    return { made, asked };
  }

  it('are measured from the check-in before the period, pages back', async () => {
    const pages = [
      [checkin('a', FRIDAY, 60), checkin('a', FRIDAY - DAY, 50)],
      [checkin('a', FRIDAY - 2 * DAY, 45), checkin('a', FRIDAY - 20 * DAY, 20)],
      [checkin('a', FRIDAY - 40 * DAY, 5)],
    ];
    const { made, asked } = await withGoals(['a'], (_, __, cursor) => {
      const at = Number(cursor ?? 0);
      return Promise.resolve({ checkins: pages[at] ?? [], nextCursor: String(at + 1) });
    });
    const { figures } = await review(made);
    expect(figures.goals).toMatchObject({
      value: { goals: [{ percent: 60, gained: 40, checkins: 3 }], leftOut: 0 },
    });
    expect(asked).toHaveBeenCalledTimes(2);
  });

  it('are counted where they are too many, or their check-ins are', async () => {
    const ids = Array.from({ length: 43 }, (_, at) => String(at));
    const { made } = await withGoals(ids, (_, goalId) =>
      Promise.resolve({
        checkins: [checkin(goalId, FRIDAY, 60)],
        nextCursor: goalId === '7' ? 'on' : null,
      }),
    );
    const { figures, markdown } = await review(made);
    expect(figures.goals).toMatchObject({ value: { leftOut: 4 } });
    expect(markdown).toContain('Goal 6:');
    expect(markdown).not.toContain('Goal 7:');
    expect(markdown).toContain('too many check-ins to look through: 4');
  });

  it('are the others where one was deleted meanwhile', async () => {
    const { made } = await withGoals(['a', 'b'], (_, goalId) =>
      goalId === 'a'
        ? Promise.reject(new BackendError(404))
        : Promise.resolve({ checkins: [checkin(goalId, FRIDAY, 60)], nextCursor: null }),
    );
    const { figures } = await review(made);
    expect(figures.goals).toMatchObject({ value: { goals: [{ title: 'Goal b' }], leftOut: 0 } });
  });
});

describe('a review nobody waits for any more', () => {
  it('asks for nothing further, and says nothing of what it did not get', async () => {
    const made = await makeToday();
    const board = scopeOf(made).boards.find(({ id }) => id === made.boardId);
    if (!board) throw new Error('the board is not listed');
    const stop = new AbortController();
    const reading = vi.spyOn(made.backend, 'cards').mockImplementation(() => {
      stop.abort();
      return Promise.resolve([]);
    });
    const { entries, summary } = await made.backend.time.listTimeEntries({});
    const [entry] = entries.length > 0 ? entries : [await log(made, FRIDAY - DAY)];
    if (!entry) throw new Error('nothing was logged');
    const listing = vi.spyOn(made.backend.time, 'listTimeEntries').mockImplementation(() => {
      stop.abort();
      return Promise.resolve({ entries: Array.from({ length: 200 }, () => entry), summary });
    });
    const { failures } = await review(made, {
      boards: Array.from({ length: 9 }, () => board),
      signal: stop.signal,
    });
    expect(reading.mock.calls.length).toBeLessThanOrEqual(2);
    expect(listing.mock.calls.length).toBeLessThanOrEqual(1);
    expect(failures).toEqual([]);
  });
});
