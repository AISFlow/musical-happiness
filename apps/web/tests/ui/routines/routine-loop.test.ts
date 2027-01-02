/**
 * The routines with the reader's own day, as the page puts them together: a place in the plan
 * of today and the focus timer, for who reads the space now and while it is open to them.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { DayPlan, type PlannedNext } from '$lib/features/today/day-plan.svelte.ts';
import { focusSession } from '$lib/features/today/focus-session.svelte.ts';
import RoutinesScreen from '$lib/features/routines/RoutinesScreen.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import RoutinesPage from '../../../src/app/RoutinesPage.svelte';
import { settle } from '../../state/support.ts';
import { browserLocks, makeToday, NOON_IN_SEOUL, stopClock } from '../today/support.ts';

const TITLE = 'Stretch in private';

beforeEach(() => {
  stopClock();
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** A workspace with two routines of the reader's. */
async function world() {
  const made = await makeToday();
  const { workspaceId } = made;
  const api = await made.backend.routines();
  const create = (title: string) =>
    api.create(workspaceId, {
      title,
      icon: '',
      color: 'green',
      kind: 'check',
      unit: '',
      targetValue: 1,
      targetDaysPerWeek: 7,
    });
  const routine = await create(TITLE);
  const read = await create('Read');
  return { ...made, api, routine, read };
}
async function opened() {
  const made = await world();
  const { workspace, workspaceId } = made;
  const { unmount } = render(RoutinesPage, { workspace, workspaceId });
  await screen.findAllByTestId('routine-plan');
  return { ...made, unmount };
}

const cardOf = (title: string) => {
  const found = screen
    .getAllByTestId('routine-card')
    .find((one) => one.textContent.includes(title));
  if (!found) throw new Error(`no card of ${title}`);
  return within(found);
};
const planOf = (title: string) => cardOf(title).getByTestId('routine-plan');
/** Another tab at the plan of today; gives what lets go of it. */
const planHeld = ({ workspace, workspaceId }: Awaited<ReturnType<typeof opened>>) =>
  browserLocks().hold(`fvoci:day-plan:${workspace.me?.id}:${workspaceId}:2026-12-27`);
/** Plans the routine, and waits for its turn at the plan to have come. */
const plan = async (title: string): Promise<void> => {
  await fireEvent.click(planOf(title));
  await settle();
};
const said = () => screen.getByTestId('routine-said').textContent;
const plans = () =>
  Array.from({ length: localStorage.length }, (_, at) => localStorage.key(at) ?? '')
    .filter((key) => key.startsWith('fvoci:day-plan:'))
    .map((key) => [key, localStorage.getItem(key) ?? ''] as const);

describe('planning a routine for today', () => {
  it('puts it at the next free time, once, by its identifier alone', async () => {
    const { routine, unmount, workspace, workspaceId } = await opened();
    await plan(TITLE);
    expect(planOf(TITLE)).toHaveTextContent(m.routine_planned_today());
    expect(planOf(TITLE)).toHaveAttribute('aria-disabled', 'true');
    expect(planOf('Read')).toHaveTextContent(m.routine_plan_today());
    expect(said()).toMatch(/Stretch in private.*12:00/);

    await plan(TITLE);
    const [kept, ...others] = plans();
    expect(others).toEqual([]);
    expect(kept?.[0]).toContain(`${workspace.me?.id}:${workspaceId}:2026-12-27`);
    expect(kept?.[1].match(/"routine"/g)).toHaveLength(1);
    expect(kept?.[1]).toContain(routine.id);
    expect(kept?.[1]).not.toContain(TITLE);

    unmount();
    render(RoutinesPage, { workspace, workspaceId });
    await screen.findAllByTestId('routine-plan');
    expect(planOf(TITLE)).toHaveTextContent(m.routine_planned_today());
  });

  it('says that the day has no room left', async () => {
    await opened();
    vi.setSystemTime(Date.UTC(2026, 11, 27, 14, 55));
    await plan(TITLE);
    expect(said()).toBe(m.today_plan_no_room({ title: TITLE }));
    expect(plans()).toEqual([]);
  });

  it('says that the browser keeps no plan, and shows the routine as it was', async () => {
    const made = await opened();
    const write = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    await plan(TITLE);
    expect(said()).toBe(m.today_plan_not_saved());
    expect(planOf(TITLE)).toHaveTextContent(m.routine_plan_today());
    write.mockRestore();
    // Another tab is at the plan. What was said is taken away: said again, it is heard again.
    await planHeld(made);
    await plan(TITLE);
    expect([said(), plans()]).toEqual(['', []]);
  });

  it('is asked for once while another tab is at the plan, and shows that it waits', async () => {
    const letGo = await planHeld(await opened());
    const asked = vi.spyOn(DayPlan.prototype, 'planNext');
    for (let presses = 0; presses < 2; presses += 1) await plan(TITLE);
    expect(asked).toHaveBeenCalledOnce();
    expect(planOf(TITLE)).toHaveAttribute('aria-busy', 'true');
    expect(planOf(TITLE)).toHaveAttribute('aria-disabled', 'true');
    expect(planOf('Read')).toHaveAttribute('aria-busy', 'false');
    expect(planOf('Read')).not.toHaveAttribute('aria-disabled');
    await letGo();
    await settle();
    expect(planOf(TITLE)).toHaveAttribute('aria-busy', 'false');
    expect(planOf(TITLE)).toHaveTextContent(m.routine_planned_today());
  });

  it('is not offered for one that is done, unless it is planned already', async () => {
    const { api, routine, read, workspace, workspaceId, unmount } = await opened();
    await plan('Read');
    for (const { id } of [routine, read]) {
      await api.putLog(workspaceId, id, '2026-12-27', { value: 1 });
    }
    unmount();
    render(RoutinesPage, { workspace, workspaceId });
    await screen.findAllByTestId('routine-focus');
    expect(cardOf(routine.title).queryByTestId('routine-plan')).toBeNull();
    expect(planOf('Read')).toHaveTextContent(m.routine_planned_today());
  });
});

describe('a wait for the turn at the plan', () => {
  const told = () => screen.getByTestId('routine-plan-wait').textContent.trim();
  /** The screen whose routines are planned as the test says so; its timers wait for the test, or go on. */
  async function waited({ isTimed = true, answers = [] as PlannedNext[] } = {}) {
    const { workspace, workspaceId } = await world();
    const turns: (() => void)[] = [];
    const onPlanToday = () =>
      new Promise<PlannedNext>((resolve) => {
        const answer = answers[turns.length] ?? 'refused';
        turns.push(() => {
          resolve(answer);
        });
      });
    const loop = { isPlannedToday: () => false, onPlanToday, onFocus: () => Promise.resolve(true) };
    const { unmount } = render(RoutinesScreen, { workspace, workspaceId, loop });
    await screen.findAllByTestId('routine-plan');
    if (isTimed) vi.useFakeTimers();
    const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms);
    return { turns, pass, unmount };
  }

  it('is told to nobody where it is over in less than 300 ms', async () => {
    const { turns, pass } = await waited();
    await fireEvent.click(planOf(TITLE));
    await pass(299);
    expect(told()).toBe('');
    turns[0]?.();
    await pass(1000);
    expect([told(), said()]).toEqual(['', m.today_plan_not_saved()]);
  });

  it('is told after 300 ms, whatever is pressed since, until the last of them is over', async () => {
    const { turns, pass } = await waited();
    const region = screen.getByTestId('routine-plan-wait');
    expect(region).toHaveAttribute('aria-live', 'polite');
    expect(region).toHaveAttribute('aria-atomic', 'true');
    await fireEvent.click(planOf(TITLE));
    await pass(200);
    await fireEvent.click(planOf('Read'));
    await pass(99);
    expect(told()).toBe('');
    for (const over of [() => undefined, turns[0]]) {
      over?.();
      await pass(1);
      expect(told()).toBe(m.today_plan_updating());
    }
    turns[1]?.();
    await pass(0);
    expect([told(), said()]).toEqual(['', m.today_plan_not_saved()]);
    expect(screen.getByTestId('routine-plan-wait')).toBe(region);
  });

  it('is told 300 ms after it began itself, where an older one is over before', async () => {
    const { turns, pass } = await waited();
    await fireEvent.click(planOf(TITLE));
    await pass(140);
    await fireEvent.click(planOf('Read'));
    await pass(10);
    turns[0]?.();
    await pass(289);
    expect(told()).toBe('');
    await pass(1);
    expect(told()).toBe(m.today_plan_updating());
  });

  it('is of the day it began on, and holds up nothing of the next', async () => {
    const at = NOON_IN_SEOUL + 2 * 86_400_000;
    const { turns } = await waited({ isTimed: false, answers: ['no-room', 'no-room', { at }] });
    const shownAgain = async (day: number) => {
      vi.setSystemTime(NOON_IN_SEOUL + day * 86_400_000 + 1000);
      document.dispatchEvent(new Event('visibilitychange'));
      await settle();
    };
    for (const [day, busy] of [
      [0, 'true'],
      [1, 'false'],
    ] as const) {
      await fireEvent.click(planOf(TITLE));
      await shownAgain(day);
      expect(planOf(TITLE)).toHaveAttribute('aria-busy', busy);
    }
    await fireEvent.click(planOf(TITLE));
    expect(turns).toHaveLength(2);
    // The one of the day before ends: the one of today goes on.
    turns[0]?.();
    await settle();
    expect(planOf(TITLE)).toHaveAttribute('aria-busy', 'true');
    expect(said()).toBe('');

    // And where it ends after the one of today, what is said of today stays.
    await shownAgain(2);
    await fireEvent.click(planOf(TITLE));
    turns[2]?.();
    await settle();
    const added = said();
    expect(added).toContain('planned today');
    turns[1]?.();
    await settle();
    expect(said()).toBe(added);
  });

  it('leaves no timer behind where the page is gone before it is told', async () => {
    const { turns, pass, unmount } = await waited();
    await fireEvent.click(planOf(TITLE));
    await pass(1); // Svelte has a timer of its own, of no length, for a press.
    expect(vi.getTimerCount()).toBe(1);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
    turns[0]?.();
    await pass(1000);
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe('a focus on a routine', () => {
  it('sets the timer of the page going on it', async () => {
    const { workspace, workspaceId, routine } = await opened();
    const focusOn = vi.spyOn(focusSession(workspace) ?? { focusOn: vi.fn() }, 'focusOn');
    await fireEvent.click(cardOf(TITLE).getByTestId('routine-focus'));
    await waitFor(() => {
      expect(said()).toBe(m.my_work_focus_started({ title: TITLE }));
    });
    const target = { kind: 'routine', workspaceId, containerId: '', refId: routine.id };
    expect(focusOn).toHaveBeenCalledExactlyOnceWith(target, TITLE);
  });
});

describe('what came of a press', () => {
  it('takes no room before anything is said, and is said to nobody once the page is gone', async () => {
    const { unmount } = await opened();
    expect(screen.getByTestId('routine-said').childElementCount).toBe(0);
    const wait = vi.spyOn(globalThis, 'setTimeout');
    await plan(TITLE);
    const said = () => wait.mock.calls.filter(([, ms]) => ms === 8000).length;
    expect(said()).toBe(1);
    await fireEvent.click(cardOf(TITLE).getByTestId('routine-focus'));
    unmount();
    await settle();
    expect(said()).toBe(1);
  });
});

describe('a reader who may not have the space', () => {
  const locks = (workspace: Workspace) => {
    if (workspace.info) workspace.info = { ...workspace.info, passwordRequired: true };
  };
  const enters = (workspace: Workspace) => {
    if (workspace.info) workspace.info = { ...workspace.info, id: 'another' };
  };

  it.each([
    ['a space that locked', locks],
    ['another space', enters],
  ])('has neither in %s, nor what they asked for before it', async (_name, change) => {
    const { workspace } = await opened();
    const focusOn = vi.spyOn(focusSession(workspace) ?? { focusOn: vi.fn() }, 'focusOn');
    await fireEvent.click(cardOf(TITLE).getByTestId('routine-focus'));
    change(workspace);
    await settle();
    await waitFor(() => {
      expect(screen.queryByTestId('routine-focus')).toBeNull();
    });
    expect(focusOn).not.toHaveBeenCalled();
    expect(screen.queryByText(m.my_work_focus_started({ title: TITLE }))).toBeNull();
  });

  it('has a plan of their own when somebody else signs in', async () => {
    const { workspace } = await opened();
    await plan(TITLE);
    expect(said()).not.toBe('');
    if (workspace.me) workspace.me = { ...workspace.me, id: 'somebody-else' };
    await waitFor(() => {
      expect(planOf(TITLE)).toHaveTextContent(m.routine_plan_today());
    });
    expect(said()).toBe('');
  });
});
