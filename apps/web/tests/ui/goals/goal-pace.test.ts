/**
 * The pace of the goals on their page: the strip that narrows the list, and the goal opened
 * with its forecast, the boards it is linked to and the check-in drafted from them.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { GOALS } from '$lib/api/contract-bounds.ts';
import GoalCheckins from '$lib/features/goals/GoalCheckins.svelte';
import GoalsWorkspace from '$lib/features/goals/GoalsWorkspace.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { displayCalendarDate } from '$lib/logic/format.ts';
import type { Goal, GoalProgressPoint, GoalView, KeyResultView } from '$lib/logic/goal-wire.ts';
import type { Container } from '$lib/logic/wire.ts';
import { BackendError } from '$lib/state/backend.ts';
import type { CreateGoalCheckinRequest, GoalDetail, GoalsApi } from '$lib/state/goal-types.ts';
import type { GoalsStore } from '$lib/state/goals.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import GoalsPage from '../../../src/app/GoalsPage.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import { settle } from '../../state/support.ts';
import { makeToday } from '../today/support.ts';
import { BOARD, byHand, card, CARDS, DAY } from './support.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const TEN = { startDate: '2026-12-01', dueDate: '2026-12-10' };
const KR = {
  id: 'k1',
  title: 'Cards shipped',
  sourceKind: 'board_cards_done',
  sourceContainerId: 'b1',
  sourceTitle: 'Secret launch',
  sourceReadable: true,
  live: true,
  startValue: 0,
  currentValue: 1,
  targetValue: 4,
  unit: '',
  weight: 1,
  progressPercent: 25,
} as unknown as KeyResultView;

function goal(id: string, percent: number, change: Partial<Goal> = TEN, linked = false): GoalView {
  return {
    goal: {
      id,
      workspaceId: 'w1',
      parentGoalId: null,
      ownerUserId: 'u1',
      createdBy: 'u1',
      title: `Goal ${id}`,
      description: '',
      periodLabel: '2026',
      startDate: null,
      dueDate: null,
      status: 'on_track',
      sortOrder: 0,
      archivedAt: null,
      createdAt: 1,
      updatedAt: 1,
      ...change,
    },
    progressPercent: percent,
    keyResults: linked ? [KR] : [],
    latestCheckin: null,
    needsCheckin: false,
  };
}

/** Two check-ins a week apart, the later one yesterday: 20 points of progress between them. */
const HISTORY: GoalProgressPoint[] = [
  { postedAt: Date.UTC(2026, 10, 28, 3), progressPercent: 5, status: 'on_track' },
  { postedAt: Date.UTC(2026, 11, 5, 3), progressPercent: 25, status: 'on_track' },
];

function apiOf(views: GoalView[], postCheckin = vi.fn()): GoalsApi {
  return {
    list: () =>
      Promise.resolve({ goals: views, periods: [], activeCount: views.length, activeLimit: 200 }),
    get: (_workspaceId: string, id: string) =>
      Promise.resolve({
        view: views.find((view) => view.goal.id === id),
        childGoalIds: [],
        history: HISTORY,
      }),
    checkins: () => Promise.resolve({ checkins: [], nextCursor: null }),
    postCheckin,
  } as unknown as GoalsApi;
}

function open(
  views: GoalView[],
  goalId?: string,
  cards: ReturnType<typeof byHand>['cards'] = () => Promise.resolve(CARDS),
  board: object = BOARD,
) {
  const [postCheckin, report] = [vi.fn(() => Promise.resolve()), vi.fn()];
  const api = apiOf(views, postCheckin);
  const workspace = {
    me: { id: 'u1', username: 'bob', displayName: 'Bob' },
    info: { id: 'w1', name: 'Product', role: 'member' },
    containers: [BOARD],
    backend: {
      goals: () => Promise.resolve(api),
      container: (id: string) => Promise.resolve({ ...board, id }),
      cards,
    },
    learnUsers: () => Promise.resolve(),
    ends: vi.fn(() => false),
    report,
    userName: () => 'Bob',
  } as unknown as Workspace;
  const props = {
    workspace,
    workspaceId: 'w1',
    goalId,
    day: DAY,
    goalHref: () => '/goal',
    containerHref: () => '/board',
    onGoal: vi.fn(),
    onOpenContainer: vi.fn(),
  };
  const { rerender } = render(GoalsWorkspace, props);
  const go = (id?: string) => rerender({ ...props, goalId: id });
  return { api, go, postCheckin, report };
}

const cardsShown = () =>
  screen.queryAllByTestId('goal-card').map((one) => /Goal \w+/.exec(one.textContent)?.[0]);
const progress = () => screen.getByTestId<HTMLTextAreaElement>('checkin-progress');
const draft = () => fireEvent.click(screen.getByTestId('goal-draft'));

describe('the strip of paces', () => {
  const VIEWS = [
    goal('ahead', 60),
    goal('late', 5),
    goal('later', 0),
    goal('open', 10, {}),
    goal('gone', 0, { ...TEN, status: 'dropped' }),
  ];

  it('has a pill for each pace there is, and lists the goals at the one pressed', async () => {
    open(VIEWS);
    const strip = within(await screen.findByTestId('goal-pace-strip'));
    expect(strip.getAllByRole('button').map((one) => one.textContent.trim())).toEqual([
      expect.stringMatching(/On pace\s+1/),
      expect.stringMatching(/Behind pace\s+2/),
      expect.stringMatching(/Dates missing\s+1/),
    ]);
    expect(cardsShown()).toHaveLength(5);
    const late = within(screen.getAllByTestId('goal-card')[1] ?? document.body);
    expect(late.getByTestId('goal-pace')).toHaveTextContent('Behind pace');
    expect(late.getByText(m.goal_pace_left({ days: 5 }))).toBeInTheDocument();
    const behind = strip.getByTestId('goal-pace-behind');
    await fireEvent.click(behind);
    expect(behind).toHaveAttribute('aria-pressed', 'true');
    expect(cardsShown()).toEqual(['Goal late', 'Goal later']);
    // The counts are of all of them still, for another to be chosen.
    expect(strip.getAllByRole('button')).toHaveLength(3);
    await fireEvent.click(behind);
    expect(cardsShown()).toHaveLength(5);
  });

  it('is cleared with the rest by the pill of all goals, which says that it is not on', async () => {
    open(VIEWS);
    await fireEvent.click(await screen.findByTestId('goal-pace-on_track'));
    expect(cardsShown()).toEqual(['Goal ahead']);
    expect(screen.getByTestId('goals-all')).toHaveAttribute('aria-pressed', 'false');
    await fireEvent.click(screen.getByTestId('goals-all'));
    await waitFor(() => {
      expect(cardsShown()).toHaveLength(5);
    });
    expect(screen.getByTestId('goals-all')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('goal-pace-on_track')).toHaveAttribute('aria-pressed', 'false');
  });
});

describe('the forecast of a goal', () => {
  const dated = (text: string) =>
    displayCalendarDate(text as CalendarDate, { locale: 'en', timeZone: DAY.timeZone });
  // 75% are left at 20 a week: 27 days, the 6th the first of them.
  const date = dated('2027-01-01');

  it.each([
    ['in time', { ...TEN, dueDate: '2027-01-01' }, m.goal_forecast_in_time],
    ['late', { ...TEN, dueDate: '2026-12-31' }, m.goal_forecast_late],
    ['in time, by a due day alone', { dueDate: '2027-01-01' }, m.goal_forecast_in_time],
    ['late, by a due day alone', { dueDate: '2026-12-31' }, m.goal_forecast_late],
    ['and neither without a due day', { startDate: '2026-12-01' }, m.goal_forecast_done],
  ])('says when it would be done: %s', async (_name, days, words) => {
    open([goal('one', 25, days)], 'one');
    const forecast = await screen.findByTestId('goal-forecast');
    expect(forecast).toHaveTextContent('+20% a week');
    expect(within(forecast).getByText(words({ date }))).toBeInTheDocument();
  });

  it.each([
    ['a week', { dueDate: '2026-12-26' }, '25% a week'],
    ['the days left, of which there are no seven', TEN, `75% by ${dated('2026-12-10')}`],
  ])('says what it takes in %s', async (_name, days, text) => {
    open([goal('one', 25, days)], 'one');
    const needed = (await screen.findByText(m.goal_rate_needed())).nextElementSibling;
    expect(needed).toHaveTextContent(text);
  });
});

describe('the boards of a goal', () => {
  it('are counted: how many cards, done and late, and named in no link', async () => {
    open([goal('one', 25, TEN, true)], 'one');
    await screen.findByText(m.goal_linked_done({ done: 1, total: 3, percent: 33 }));
    const linked = screen.getByTestId('goal-linked');
    expect(linked).toHaveTextContent(m.goal_linked_overdue({ count: 1 }));
    expect(within(linked).queryByRole('link')).toBeNull();
  });

  it('are dropped when they are answered after the reader went to another goal', async () => {
    const { answers, asked, bounds, cards } = byHand();
    const views = [goal('one', 25, TEN, true), goal('two', 25, TEN, true)];
    const { go } = open(views, 'one', cards);
    await asked(1);
    await go('two');
    await asked(2);
    expect(bounds.map(({ signal }) => signal.aborted)).toEqual([true, false]);
    answers[1]?.([card('2026-12-20', true)]);
    const whole = m.goal_linked_done({ done: 1, total: 1, percent: 100 });
    await screen.findByText(whole);
    answers[0]?.(CARDS);
    await settle();
    expect(screen.getByTestId('goal-linked')).toHaveTextContent(whole);
  });

  it('are counted anew when the goal is read anew, though no key result moved', async () => {
    const cards = vi.fn(() => Promise.resolve(CARDS));
    open([goal('one', 25, TEN, true)], 'one', cards);
    await screen.findByText(/1 of 3 cards done/);
    cards.mockResolvedValue([...CARDS, card('2026-12-03')]);
    await fireEvent.click(screen.getByTestId('checkin-submit'));
    expect(await screen.findByText(/1 of 4 cards done/)).toBeInTheDocument();
    expect(screen.getByText(m.goal_linked_overdue({ count: 2 }))).toBeInTheDocument();
  });

  it.each([
    ['has no rule', { doneWhen: null }, m.goal_linked_no_rule({ title: BOARD.title }), true],
    ['is private', { visibility: 'private' }, m.goal_linked_private(), false],
  ])('say so where one %s, and are drafted from where all may read it', async (...row) => {
    const [, change, line, drafted] = row;
    const cards = () => Promise.resolve(CARDS);
    open([goal('one', 25, TEN, true)], 'one', cards, { ...BOARD, ...change });
    expect(await screen.findByText(line)).toBeInTheDocument();
    await draft();
    expect(progress().value.includes('Linked cards')).toBe(drafted);
  });

  it('are counted anew for another reader, who is shown nothing asked for before them', async () => {
    const { workspace, workspaceId } = await makeToday();
    const { answers, asked, cards } = byHand();
    Object.assign(workspace.backend, {
      goals: () => Promise.resolve(apiOf([goal('one', 25, TEN, true)])),
      container: () => Promise.resolve(BOARD),
      cards,
    });
    workspace.containers = [BOARD as unknown as Container];
    render(GoalsPage, { workspace, router: new Router(''), workspaceId, goalId: 'one' });
    await asked(1);
    if (workspace.me) workspace.me = { ...workspace.me, id: 'somebody-else' };
    await asked(2);
    answers[0]?.(CARDS);
    await settle();
    expect(screen.getByTestId('goal-linked')).toHaveTextContent(m.goal_linked_reading());
  });

  it('are left out where the reader may not read one, and asked for again where it failed', async () => {
    const cards = vi.fn(() => Promise.reject(new BackendError(403)));
    open([goal('one', 25, TEN, true)], 'one', cards);
    await waitFor(() => {
      expect(cards).toHaveBeenCalledOnce();
      expect(screen.queryByTestId('goal-linked')).toBeNull();
    });
    cleanup();

    const flaky = vi.fn(() => Promise.resolve(CARDS)).mockRejectedValueOnce(new BackendError(500));
    const { report } = open([goal('one', 25, TEN, true)], 'one', flaky);
    expect(await screen.findByText(m.goal_linked_failed())).toBeInTheDocument();
    expect(report).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByRole('button', { name: m.app_retry() }));
    expect(await screen.findByText(/1 of 3 cards done/)).toBeInTheDocument();
  });
});

/** Whether the panes stand side by side, as the page is told; the answer turns that. */
function sideBySide(wide: boolean) {
  const query = Object.assign(new EventTarget(), { matches: wide });
  vi.spyOn(window, 'matchMedia').mockReturnValue(query as unknown as MediaQueryList);
  return (next: boolean) => {
    query.matches = next;
    query.dispatchEvent(new Event('change'));
    return settle();
  };
}

describe('the page of the goals', () => {
  it.each([true, false])(
    'keeps the list until a goal is shown (side by side: %s)',
    async (wide) => {
      sideBySide(wide);
      const { api, go } = open([goal('one', 25), goal('two', 25)]);
      const list = await screen.findByTestId('goals-list');
      const { parentElement: reading } = screen.getByTestId('goals-detail-pane');
      const { parentElement: page } = list;
      if (!page || !reading) throw new Error('no panes');
      const [listed, read] = wide ? [list, reading] : [page, page];
      const scroll = (box: HTMLElement, top: number) => {
        box.scrollTop = top;
        return fireEvent.scroll(box);
      };
      await scroll(listed, 900);
      // Not answered yet, and then refused: no goal is shown.
      let refuse = (_error: Error): void => undefined;
      const unanswered = new Promise<never>((_, reject) => (refuse = reject));
      const get = vi.spyOn(api, 'get').mockReturnValueOnce(unanswered);
      await go('two');
      expect(listed.scrollTop).toBe(900);
      refuse(new BackendError(500));
      await settle();
      expect(listed.scrollTop).toBe(900);

      if (wide) await scroll(read, 300);
      await go('one');
      await screen.findByTestId('goal-forecast');
      expect([listed.scrollTop, read.scrollTop]).toEqual([wide ? 900 : 0, 0]);
      // Read anew, it is the same goal still.
      await scroll(read, 300);
      await fireEvent.click(screen.getByTestId('checkin-submit'));
      await waitFor(() => {
        expect(get).toHaveBeenCalledTimes(3);
      });
      await settle();
      expect(read.scrollTop).toBe(300);
      await go('two');
      await settle();
      expect(read.scrollTop).toBe(0);
      await go();
      expect(listed.scrollTop).toBe(900);
    },
  );

  it.each([
    ['from its start after the goal shown then', 'one', 0],
    ['from where the page stood', undefined, 120],
  ])('gone narrow again, reads the list on %s', async (_from, shown, top) => {
    const turn = sideBySide(false);
    const { go } = open([goal('one', 25)]);
    const { parentElement: page } = await screen.findByTestId('goals-list');
    if (!page) throw new Error('no page');
    page.scrollTop = 900;
    await fireEvent.scroll(page);
    await go(shown);
    if (shown) await screen.findByTestId('goal-forecast');
    await turn(true);
    // As the browser leaves a page that has less to scroll, which it tells of later or not at all.
    page.scrollTop = 120;
    await turn(false);
    await go('one');
    await screen.findByTestId('goal-forecast');
    expect(page.scrollTop).toBe(shown ? 120 : 0);
    await go();
    expect(page.scrollTop).toBe(top);
  });
});

describe('the draft of a check-in', () => {
  it('is put after what is written, to go over, and posted by nobody', async () => {
    const { postCheckin } = open([goal('one', 25, TEN, true)], 'one');
    await screen.findByText(/1 of 3 cards done/);
    await fireEvent.input(progress(), { target: { value: 'Mine' } });
    await draft();
    const drafted = [
      'Mine',
      '- Progress: 25%',
      '- Pace: Slipping, 50% of the time gone, days left: 5',
      '- Cards shipped: 1 / 4',
      '- Linked cards: 1 of 3 done, overdue: 1',
    ].join('\n');
    expect(progress()).toHaveValue(drafted);
    await waitFor(() => {
      expect(progress()).toHaveFocus();
    });
    // Asked for again, it takes its own place.
    await draft();
    expect(progress()).toHaveValue(drafted);
    expect(postCheckin).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId('checkin-submit'));
    await waitFor(() => {
      expect(postCheckin).toHaveBeenCalledOnce();
    });
  });

  it('says that it has no room, and leaves what is written', async () => {
    open([goal('one', 25)], 'one');
    const button = await screen.findByTestId('goal-draft');
    const written = 'a'.repeat(GOALS.checkinNoteMaxChars);
    await fireEvent.input(progress(), { target: { value: written } });
    await draft();
    expect(progress()).toHaveValue(written);
    expect(button).toHaveAccessibleDescription(m.goal_draft_full());
  });

  it('is not offered for a goal that takes no check-in', async () => {
    open([goal('one', 25, { ...TEN, archivedAt: 1 })], 'one');
    expect(await screen.findByTestId('checkin-archived-notice')).toBeInTheDocument();
    expect(screen.queryByTestId('goal-outlook')).toBeNull();
  });

  it('opens the sheet of the composer on a compact page, which is empty once posted', async () => {
    const workspace = { me: { id: 'u1' } } as unknown as Workspace;
    const checkIn = vi.fn((_goalId: string, _request: CreateGoalCheckinRequest) => undefined);
    const store = {
      checkins: [],
      nextCursor: null,
      saving: false,
      checkIn,
    } as unknown as GoalsStore;
    const detail = { view: goal('one', 25), childGoalIds: [], history: [] } as GoalDetail;
    const made = render(GoalCheckins, {
      workspace,
      store,
      detail,
      compact: true,
      sheet: false,
      save: async (write: () => Promise<unknown>) => {
        await write();
        return true;
      },
    });
    expect(screen.queryByTestId('checkin-progress')).toBeNull();
    const { draft: put } = made.component as { draft: (text: string) => boolean };
    expect(put('- new')).toBe(true);
    expect(await screen.findByTestId('checkin-progress')).toHaveValue('- new');
    expect(checkIn).not.toHaveBeenCalled();

    await fireEvent.click(screen.getByTestId('checkin-submit'));
    await waitFor(() => {
      expect(screen.queryByTestId('checkin-progress')).toBeNull();
    });
    expect(checkIn.mock.calls[0]?.[1].progressNote).toBe('- new');
    await fireEvent.click(screen.getByTestId('checkin-open'));
    expect(await screen.findByTestId('checkin-progress')).toHaveValue('');

    // The draft was posted: the same words written since are the reader's own.
    await fireEvent.input(progress(), { target: { value: '- new' } });
    expect(put('- newer')).toBe(true);
    await waitFor(() => {
      expect(progress()).toHaveValue('- new\n- newer');
    });
  });
});
