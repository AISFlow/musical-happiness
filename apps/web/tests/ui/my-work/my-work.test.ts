/**
 * The page of the reader's work: its lenses, and the quick actions with what they do when they
 * fail, where they leave the focus, and what a reader who may not edit sees.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, onTestFinished, vi } from 'vitest';

import MyWorkScreen from '$lib/features/my-work/MyWorkScreen.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { cardProperty, type Card } from '$lib/logic/wire.ts';
import type { PlannedNext } from '$lib/features/today/day-plan.svelte.ts';
import { READ_ONLY_PERMISSIONS, type Backend } from '$lib/state/backend.ts';

import {
  parseRoute,
  routePath,
  settled,
  shownContainerId,
  workspaceIdOf,
} from '../../../src/app/route-path.ts';
import { OWNER, settle, STATUS } from '../../state/support.ts';
import { NOON_IN_SEOUL, type TodayMade } from '../today/support.ts';

import {
  firstOf,
  groups,
  held,
  list,
  look,
  onOpenCard,
  open,
  opened,
  press,
  refused,
  ROW,
  said,
  titles,
  world,
} from './support.ts';

const stored = async ({ backend, boardId }: TodayMade, { id }: Card, property: string) =>
  cardProperty(await backend.card(boardId, id), property);
/** Changes of a card that are answered with `then`, once the test lets them. */
function holdPatch({ backend }: TodayMade, then: Backend['patchCard']) {
  const { answer, asked } = held();
  const patch = vi.spyOn(backend, 'patchCard');
  patch.mockImplementation((...sent) => asked.then(() => then(...sent)));
  return { answer, patch };
}

describe('the page of the reader’s work', () => {
  it('has an address of its own, in its workspace and behind no board', () => {
    const route = { kind: 'my-work', workspaceId: 'w1' } as const;
    expect(parseRoute('/w/w1/my-work', '')).toEqual(route);
    expect(parseRoute('/w/w1/my-work/more', '')).toEqual({ kind: 'unknown' });
    expect(routePath(route, '')).toBe('/w/w1/my-work');
    const told = [settled(route), workspaceIdOf(route), shownContainerId(route)];
    expect(told).toEqual([route, 'w1', undefined]);
  });

  it('shows each lens with its count, and arranges and narrows it', async () => {
    await opened();
    expect([titles(), groups()]).toEqual([['Late'], ['Overdue 1']]);
    const counts = [...document.querySelectorAll('[data-kpi] dd')].map((one) => one.textContent);
    expect(counts).toEqual(['1', '1', '1', '1']);

    await press('my-work-with-done');
    expect([titles(), groups()]).toEqual([
      ['Late', 'Finished'],
      ['Overdue 1', 'Earlier 1'],
    ]);
    // The lens counts what it shows; the headline, what is open.
    expect(screen.getByTestId('my-work-lens-assigned')).toHaveTextContent('2');
    expect(document.querySelector('[data-kpi="assigned"] dd')).toHaveTextContent('1');
    await look('due');
    expect(titles()).toEqual(['Late', 'Nobody']);
    await fireEvent.change(screen.getByTestId('my-work-grouping'), { target: { value: 'status' } });
    expect(groups()).toEqual(['To do 1', 'Doing 1']);
    await look('unassigned');
    expect([titles(), groups()]).toEqual([['Nobody'], ['This week 1']]);
    await look('completed');
    expect([titles(), groups()]).toEqual([['Finished'], ['Completed 1']]);

    await fireEvent.input(screen.getByTestId('my-work-search'), { target: { value: 'nobody' } });
    expect(screen.getByTestId('my-work-lens-unassigned')).toHaveTextContent('1');
    await press('my-work-clear');
    expect(titles()).toEqual(['Finished']);
  });

  it('opens a card on its board, and leaves a new tab to the browser', async () => {
    const made = await opened();
    const link = screen.getByTestId('my-work-title');
    expect(link).toHaveAttribute('href', `/${made.boardId}/${made.late.id}`);
    await fireEvent.click(link, { ctrlKey: true });
    expect(onOpenCard).not.toHaveBeenCalled();
    await fireEvent.click(link);
    expect(onOpenCard).toHaveBeenCalledExactlyOnceWith(made.boardId, made.late.id);
  });
});

describe('the quick actions', () => {
  it('makes a card done, and open again in the status it had', async () => {
    const made = await opened();
    await press('my-work-done');
    expect(await screen.findByTestId('my-work-empty')).toBeInTheDocument();
    await settle();
    expect(await stored(made, made.late, STATUS)).toBe('done');
    await look('completed');
    // The latest changed is first.
    expect(titles()).toEqual(['Late', 'Finished']);
    await fireEvent.click(firstOf(screen.getAllByTestId('my-work-done')));
    await settle();
    expect(await stored(made, made.late, STATUS)).toBe('doing');
    expect(titles()).toEqual(['Finished']);
  });

  it('moves the day a card is due, and takes and gives back a card', async () => {
    const made = await opened();
    await look('unassigned');
    const patch = vi.spyOn(made.backend, 'patchCard');
    await press('my-work-claim');
    await settle();
    expect(screen.getByTestId('my-work-lens-assigned')).toHaveTextContent('2');
    expect(patch.mock.calls[0]?.[2]).toMatchObject({ updatedProperties: { [OWNER]: made.me } });
    await look('assigned');
    // What is sent says when the card was read, for the server to refuse one changed since.
    await fireEvent.click(firstOf(screen.getAllByTestId('my-work-claim')));
    expect(patch.mock.calls[1]?.[2]).toEqual({
      deletedProperties: [OWNER],
      readAt: made.late.updatedAt,
    });
    await settle();

    screen.getByTestId('my-work-reschedule').focus();
    await fireEvent.keyDown(screen.getByTestId('my-work-reschedule'), { key: 'Enter' });
    const nextWeek = await screen.findByRole('menuitem', { name: /Next week/ });
    expect(nextWeek).toHaveTextContent('January 03, 2027');
    await fireEvent.click(nextWeek);
    await settle();
    const updatedProperties = { due: { from: '2027-01-03' } };
    expect(patch.mock.calls[2]?.[2]).toMatchObject({ updatedProperties });
  });

  it.each([
    ['my-work-done', 500],
    ['my-work-claim', 503],
  ] as const)('takes %s back when it fails, and says so', async (action, status) => {
    const made = await opened();
    const { answer } = holdPatch(made, () => Promise.reject(refused(status)));
    await press(action);
    expect(titles()).toEqual([]);
    expect(screen.getByTestId('my-work-lens-assigned')).toHaveFocus();
    answer();
    await settle();
    expect(titles()).toEqual(['Late']);
    expect(made.workspace.problems).toMatchObject([{ action: 'save' }]);
    expect(await stored(made, made.late, STATUS)).toBe('doing');
  });

  // The next is after today, the 27th, which the week from the 20th is not: it is January 3.
  it('shows the next card of one that repeats, once it is done', async () => {
    const made = await world();
    await made.backend.patchCard(made.boardId, made.late.id, {
      recurrence: { every: 1, unit: 'week', anchor: 'due' },
    });
    open(made);
    await list();
    const cards = vi.spyOn(made.backend, 'cards');
    await press('my-work-done');
    await settle();
    expect(cards).toHaveBeenCalledOnce();
    expect([titles(), groups()]).toEqual([['Late'], ['Later 1']]);
  });

  it('says that a change failed to a reader who has left', async () => {
    const made = await opened();
    const { answer } = holdPatch(made, () => Promise.reject(refused(409)));
    await press('my-work-done');
    made.unmount();
    answer();
    await settle();
    expect(made.workspace.problems).toMatchObject([{ action: 'save' }]);
  });

  it('shows a change that was written though its answer was lost', async () => {
    const made = await opened();
    const write = made.backend.patchCard.bind(made.backend);
    const lost = () => Promise.reject(refused(0));
    holdPatch(made, (...sent) => write(...sent).then(lost)).answer();
    await press('my-work-done');
    await settle();
    expect(titles()).toEqual([]);
    expect(made.workspace.problems).toMatchObject([{ action: 'save' }]);
  });

  it('keeps the focus on what was pressed, or takes it where the card has gone from', async () => {
    const made = await opened();
    await look('due');
    const write = made.backend.patchCard.bind(made.backend);
    const { answer, patch } = holdPatch(made, write);
    const claim = firstOf(screen.getAllByTestId('my-work-claim'));
    const day = firstOf(screen.getAllByTestId('my-work-reschedule'));
    claim.focus();
    await fireEvent.click(claim);
    // One change at a time: until it is answered nothing else is taken.
    expect([claim, day].map((one) => one.getAttribute('aria-disabled'))).toEqual(['true', 'true']);
    await fireEvent.click(claim);
    await fireEvent.keyDown(day, { key: 'Enter' });
    expect(patch).toHaveBeenCalledOnce();
    expect(screen.queryByRole('menuitem')).toBeNull();
    expect(claim).toHaveFocus();
    answer();
    await settle();
    expect(claim).toHaveFocus();
    expect(claim).not.toHaveAttribute('aria-disabled');

    // The next card, and with none left the lens.
    for (const left of [() => screen.getByRole('link', { name: 'Nobody' }), undefined]) {
      const done = firstOf(screen.getAllByTestId('my-work-done'));
      done.focus();
      await fireEvent.click(done);
      await settle();
      expect(left?.() ?? screen.getByTestId('my-work-lens-due')).toHaveFocus();
    }

    // Changed last, a card is first once that is answered: the focus is on what is there now.
    await look('completed');
    const last = firstOf(screen.getAllByTestId('my-work-claim').slice(2));
    last.focus();
    await fireEvent.click(last);
    await settle();
    expect(titles()).toEqual(['Finished', 'Nobody', 'Late']);
    expect(screen.getByRole('link', { name: 'Late' })).toHaveFocus();
  });

  it('plans a card once while its turn at the plan is waited for, which that one alone shows', async () => {
    const made = await world();
    await made.addCard('Soon', '2026-12-27');
    const { answer, asked } = held();
    const onPlanToday = vi.fn(() => asked.then(() => 'refused' as const));
    const { workspace, workspaceId } = made;
    const props = { workspace, workspaceId, hrefOf: () => '#', onOpenCard, onPlanToday };
    render(MyWorkScreen, { props });
    await list();
    const plans = screen.getAllByTestId('my-work-plan');
    const shown = () =>
      plans.map((one) => ['aria-busy', 'aria-disabled'].map((name) => one.getAttribute(name)));
    const pressed = firstOf(plans);
    pressed.focus();
    for (let presses = 0; presses < 2; presses += 1) await fireEvent.click(pressed);
    expect(onPlanToday).toHaveBeenCalledOnce();
    expect(shown()).toEqual([
      ['true', 'true'],
      ['false', null],
    ]);
    expect(pressed).toHaveFocus();
    answer();
    await settle();
    expect(shown()).toEqual(Array(2).fill(['false', null]));
    await fireEvent.click(pressed);
    expect(onPlanToday).toHaveBeenCalledTimes(2);
  });

  it('reads the board again when the card was changed by somebody else', async () => {
    const made = await opened();
    await made.other.patchCard(made.boardId, made.late.id, { title: 'Renamed' });
    made.backend.failNext('patchCard', refused(409));
    await press('my-work-done');
    await settle();
    expect(titles()).toEqual(['Renamed']);
  });

  it('are none for a reader who may not edit, who sees the same cards', async () => {
    const made = await world();
    const read = made.backend.container.bind(made.backend);
    vi.spyOn(made.backend, 'container').mockImplementation(async (id) => ({
      ...(await read(id)),
      permissions: { ...READ_ONLY_PERMISSIONS },
    }));
    made.world.workspace.role = 'guest';
    open(made);
    await list();
    expect(titles()).toEqual(['Late']);
    expect(screen.getByTestId('my-work-done')).toBeDisabled();
    expect(screen.getByTestId('my-work-due')).toHaveTextContent('December 20');
    for (const action of ['my-work-claim', 'my-work-reschedule']) {
      expect(screen.queryByTestId(action)).toBeNull();
    }
  });
});

describe('a wait for the turn at the plan', () => {
  const told = () => screen.getByTestId('my-work-plan-wait').textContent.trim();
  /**
   * The page with two cards to plan, each answered as the test lets it, with `answers` in turn.
   * Its timers wait for the test, but for one that changes the day: the page has its clock from
   * before.
   */
  async function waited({ isTimed = true, answers = [] as PlannedNext[] } = {}) {
    const made = await world();
    await made.addCard('Soon', '2026-12-27');
    const turns: ReturnType<typeof held>[] = [];
    const onPlanToday = (): Promise<PlannedNext> => {
      const turn = held();
      const answer = answers[turns.push(turn) - 1] ?? 'refused';
      return turn.asked.then(() => answer);
    };
    const { workspace, workspaceId } = made;
    const props = { workspace, workspaceId, hrefOf: () => '#', onOpenCard, onPlanToday };
    const { unmount } = render(MyWorkScreen, { props });
    await list();
    if (isTimed) vi.useFakeTimers();
    const [first, second] = screen.getAllByTestId('my-work-plan');
    if (!first || !second) throw new Error('two cards are to be planned');
    const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms);
    return { turns, first, second, pass, unmount };
  }

  it('is told to nobody where it is over in less than 300 ms', async () => {
    const { turns, first, pass } = await waited();
    await fireEvent.click(first);
    await pass(299);
    expect(told()).toBe('');
    firstOf(turns).answer();
    await pass(1000);
    expect(told()).toBe('');
  });

  it('is told after 300 ms, whatever is pressed since, until the last of them is over', async () => {
    const { turns, first, second, pass } = await waited();
    const region = screen.getByTestId('my-work-plan-wait');
    expect(region).toHaveAttribute('aria-live', 'polite');
    expect(region).toHaveAttribute('aria-atomic', 'true');
    await fireEvent.click(first);
    await pass(200);
    await fireEvent.click(second);
    await pass(99);
    expect(told()).toBe('');
    await pass(1);
    expect(told()).toBe("Updating today's plan…");
    turns[0]?.answer();
    await pass(0);
    expect(told()).toBe(m.today_plan_updating());
    turns[1]?.answer();
    await pass(0);
    expect(told()).toBe('');
    expect(screen.getByTestId('my-work-plan-wait')).toBe(region);
  });

  it('is told 300 ms after it began itself, where an older one is over before', async () => {
    const { turns, first, second, pass } = await waited();
    await fireEvent.click(first);
    await pass(140);
    await fireEvent.click(second);
    await pass(10);
    turns[0]?.answer();
    await pass(289);
    expect(told()).toBe('');
    await pass(1);
    expect(told()).toBe(m.today_plan_updating());
  });

  it('is of the day it began on, and keeps nothing from the plan of the next', async () => {
    const at = NOON_IN_SEOUL + 48 * 3_600_000;
    const { turns } = await waited({ isTimed: false, answers: ['no-room', 'no-room', { at }] });
    const plan = () => firstOf(screen.getAllByTestId('my-work-plan'));
    const isToldOf = () =>
      waitFor(() => {
        expect([told(), plan().ariaBusy]).toEqual([m.today_plan_updating(), 'true']);
      });
    const shownAgain = async (time: number) => {
      vi.setSystemTime(time);
      document.dispatchEvent(new Event('visibilitychange'));
      await settle();
    };
    await fireEvent.click(plan());
    await shownAgain(NOON_IN_SEOUL + 1000);
    await isToldOf();
    await shownAgain(NOON_IN_SEOUL + 24 * 3_600_000);
    expect([told(), plan().ariaBusy]).toEqual(['', 'false']);
    await fireEvent.click(plan());
    expect(turns).toHaveLength(2);
    // The one of the day before ends: the one of today goes on.
    turns[0]?.answer();
    await isToldOf();
    expect(said()).toBe('');

    // And where it ends after the one of today, what is said of today stays.
    await shownAgain(at);
    await fireEvent.click(plan());
    turns[2]?.answer();
    await settle();
    const added = said();
    expect(added).toContain('planned today');
    turns[1]?.answer();
    await settle();
    expect(said()).toBe(added);
  });

  it('leaves no timer behind where the page is gone before it is told', async () => {
    const { turns, first, pass, unmount } = await waited();
    await fireEvent.click(first);
    await pass(1); // Svelte has a timer of its own, of no length, for a press.
    expect(vi.getTimerCount()).toBe(1);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
    firstOf(turns).answer();
    await pass(1000);
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe('the list', () => {
  it('draws no row again that stays while it scrolls, and lets go of those that leave', async () => {
    const made = await world();
    const watched = new Set<Element>();
    class Watching {
      observe = (row: Element) => watched.add(row);
      unobserve = (row: Element) => watched.delete(row);
      disconnect = vi.fn();
    }
    const page = document.defaultView as unknown as { ResizeObserver: unknown };
    const { ResizeObserver: before } = page;
    page.ResizeObserver = Watching;
    onTestFinished(() => void (page.ResizeObserver = before));
    for (let at = 0; at < 40; at += 1) await made.addCard(`Card ${at}`, '2026-12-21');
    open(made);
    await list();
    const names = vi.spyOn(made.workspace, 'userName');
    const scroller = screen.getByTestId('my-work-page');
    scroller.scrollTop = 6 * ROW;
    await fireEvent.scroll(scroller);
    await settle();
    // Of some two dozen rows, those come into the page.
    expect(names.mock.calls.length).toBeGreaterThan(0);
    expect(names.mock.calls.length).toBeLessThan(10);

    await fireEvent.input(screen.getByTestId('my-work-search'), { target: { value: 'late' } });
    await settle();
    expect(titles()).toEqual(['Late']);
    expect([...watched].filter((row) => row.matches('li') && !row.isConnected)).toEqual([]);
  });
});
