/**
 * The focus timer on the screen: its clock, its lengths, what it tells a
 * screen reader, the time log at a press, and what the rest of the app shows
 * of it while the hub of today is left.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import type { Snippet } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Router } from '../../../src/app/router.svelte.ts';
import TimeHost from '../../../src/app/TimeHost.svelte';
import { focusSession } from '$lib/features/today/focus-session.svelte.ts';
import FocusHost from '$lib/features/today/FocusHost.svelte';
import FocusPill from '$lib/features/today/FocusPill.svelte';
import FocusTimer from '$lib/features/today/FocusTimer.svelte';
import type { PlanItem } from '$lib/logic/today-plan-items.ts';
import { BackendError } from '$lib/state/backend.ts';

import { settle } from '../../state/support.ts';
import { makeToday, MINUTE, startTracker, stopClock } from './support.ts';

const stops: (() => void)[] = [];

beforeEach(() => {
  localStorage.clear();
  stopClock({ ticks: true });
});

afterEach(() => {
  cleanup();
  for (const stop of stops.splice(0)) stop();
  vi.restoreAllMocks();
  vi.useRealTimers();
  history.replaceState(null, '', '/');
});

async function timing() {
  const made = await makeToday();
  const card = await made.addCard('Paper', '2026-12-27');
  const { tracker, stop } = startTracker(made);
  stops.push(stop);
  const session = focusSession(made.workspace);
  if (!session) throw new Error('nobody is signed in');
  const item: PlanItem = {
    key: `card:${card.id}`,
    kind: 'card',
    refId: card.id,
    title: 'Paper',
    place: 'Small',
    overdue: false,
    done: false,
    durationMin: 30,
    target: {
      kind: 'card',
      workspaceId: made.workspaceId,
      containerId: made.boardId,
      refId: card.id,
    },
  };
  return { ...made, card, tracker, session, item };
}

async function pass(minutes: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(minutes * MINUTE);
  await settle();
}

const clock = (): string => screen.getByTestId('focus-clock').textContent.trim();
const news = (): string => screen.getByTestId('focus-news').textContent.trim();
const press = (testId: string) => fireEvent.click(screen.getByTestId(testId));

describe('the focus timer', () => {
  it('counts down, stops for a pause, and tells a screen reader what matters', async () => {
    const { session, item } = await timing();
    render(FocusTimer, { session, items: [item] });
    expect(clock()).toBe('25:00');
    await press('focus-go');
    expect(news()).toBe('Focus started');
    await pass(5);
    expect(clock()).toBe('20:00');
    expect(screen.getByTestId('focus-clock')).toHaveAttribute('aria-live', 'off');
    await press('focus-go');
    await pass(60);
    expect(clock()).toBe('20:00');
    expect(screen.getByTestId('focus-go')).toHaveTextContent('Resume');
    await press('focus-go');
    await pass(15);
    expect(news()).toBe('Focus: 5 min left');
    await pass(4);
    expect(news()).toBe('Focus: 1 min left');
    await pass(1);
    expect(news()).toBe('Focus finished. Time for a break.');
    expect(screen.getByTestId('focus-phase')).toHaveTextContent('Short break');
    expect(screen.getByTestId('focus-round')).toHaveTextContent('1 of 4 focuses');
    expect(clock()).toBe('05:00');
  });

  it('takes a usual length or the reader’s own, and neither while it runs', async () => {
    const { session, item } = await timing();
    render(FocusTimer, { session, items: [item] });
    await press('focus-preset-50');
    expect(clock()).toBe('50:00');
    await press('focus-preset-custom');
    const field = screen.getByTestId<HTMLInputElement>('focus-custom-focusMin');
    await fireEvent.change(field, { target: { value: '40' } });
    expect(clock()).toBe('40:00');
    await fireEvent.change(field, { target: { value: '9999' } });
    expect(field).toHaveValue(180);
    await fireEvent.change(field, { target: { value: '' } });
    expect(field).toHaveValue(180);
    await press('focus-go');
    expect(screen.getByTestId('focus-preset-25')).toBeDisabled();
    expect(field).toBeDisabled();
  });

  it('starts over and skips', async () => {
    const { session, item } = await timing();
    render(FocusTimer, { session, items: [item] });
    await press('focus-go');
    await pass(3);
    await press('focus-reset');
    expect(clock()).toBe('25:00');
    await press('focus-skip');
    expect(screen.getByTestId('focus-phase')).toHaveTextContent('Short break');
  });

  it('saves focus that was not logged to the time log at a press', async () => {
    const { session, item, backend, card } = await timing();
    render(FocusTimer, { session, items: [item] });
    await fireEvent.change(screen.getByTestId('focus-target'), { target: { value: item.key } });
    await press('focus-go');
    await pass(25);
    const record = within(screen.getByTestId('focus-records')).getByRole('listitem');
    expect(record).toHaveTextContent('25m · Paper');

    const creating = vi.spyOn(backend.time, 'createTimeEntry');
    creating.mockRejectedValueOnce(new BackendError(500));
    await press('focus-save');
    await waitFor(() => {
      expect(screen.getByTestId('focus-save-problem')).toBeInTheDocument();
    });
    await press('focus-save');
    await settle();
    expect(screen.queryByTestId('focus-records')).toBeNull();
    const { entries } = await backend.time.listTimeEntries({});
    expect(entries.map((entry) => entry.blockId)).toEqual([card.id]);
  });

  it('would not count a stretch twice: a timer running for the card is stopped first', async () => {
    const { session, item, tracker, workspaceId, boardId, card } = await timing();
    render(FocusTimer, { session, items: [item] });
    session.aim(item.target, item.title);
    await press('focus-go');
    await pass(25);
    await tracker.startTimer({ workspaceId, containerId: boardId, blockId: card.id, kind: 'work' });
    await settle();
    expect(screen.getByTestId('focus-save')).toBeDisabled();
    await press('focus-stop-log');
    await settle();
    expect(tracker.active).toBeNull();
    expect(screen.getByTestId('focus-save')).toBeEnabled();
  });
});

describe('the focus timer on other pages', () => {
  it('says that a focus is over, and sets the break going from there', async () => {
    const { session, item } = await timing();
    render(FocusHost, { session });
    await session.focusOn(item.target, item.title);
    await pass(25);
    expect(screen.getByTestId('focus-toast')).toHaveTextContent('Focus finished.');
    await press('focus-toast-next');
    expect(screen.queryByTestId('focus-toast')).toBeNull();
    expect(session.state).toMatchObject({ phase: 'short', status: 'running' });
  });

  it('leaves the news to the timer where that is on the screen', async () => {
    const { session, item } = await timing();
    render(FocusHost, { session });
    render(FocusTimer, { session, items: [item] });
    await press('focus-go');
    await pass(25);
    expect(screen.queryByTestId('focus-toast')).toBeNull();
    expect(news()).toContain('Focus finished.');
  });

  it('shows the time left in the bar, which leads back to the hub', async () => {
    const { session, item } = await timing();
    const onOpen = vi.fn();
    stops.push(session.attach());
    await session.focusOn(item.target, item.title);
    await pass(1);
    render(FocusPill, { session, href: '/today', onOpen });
    const pill = screen.getByRole('link', { name: 'Focus under way: open the focus timer' });
    expect(pill).toHaveTextContent('24:00');
    expect(pill).toHaveAttribute('href', '/today');
    await fireEvent.click(pill);
    expect(onOpen).toHaveBeenCalledOnce();
  });

  it('is kept going by the host of the time log, which gives the bar its pill', async () => {
    const { workspace, session, item, tracker } = await timing();
    stops.shift()?.();
    let pill: Snippet | undefined;
    render(TimeHost, {
      workspace,
      router: new Router(''),
      openWorkspaces: [],
      onOpenLinked: vi.fn(),
      onSso: vi.fn(),
      onPill: (drawn: Snippet | undefined) => {
        pill = drawn;
      },
    });
    await settle();
    session.track(true);
    await session.focusOn(item.target, item.title);
    expect(tracker.active?.blockId).toBe(item.refId);
    expect(pill).toBeTypeOf('function');
    await pass(25);
    expect(tracker.active).toBeNull();
    expect(screen.getByTestId('focus-toast')).toBeInTheDocument();
  });
});
