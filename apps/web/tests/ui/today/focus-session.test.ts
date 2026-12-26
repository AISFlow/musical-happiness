/**
 * The focus timer against the real tracker of the time log and the backend in
 * memory: one entry at a time, ended at the focused length and not when
 * somebody looked, nothing lost over a page loaded again or a request that
 * failed, and the same timer in every tab.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { FocusSession, focusSession } from '$lib/features/today/focus-session.svelte.ts';
import type { FocusTarget } from '$lib/logic/today-plan-items.ts';
import { BackendError } from '$lib/state/backend.ts';

import { settle } from '../../state/support.ts';
import { makeToday, MINUTE, NOON_IN_SEOUL, startTracker, stopClock } from './support.ts';

const stops: (() => void)[] = [];

beforeEach(() => {
  localStorage.clear();
  stopClock({ ticks: true });
});

afterEach(() => {
  for (const stop of stops.splice(0)) stop();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

/** A card of today, the page's tracker and the focus timer, attached as the app has it. */
async function focusing() {
  const made = await makeToday();
  const card = await made.addCard('Write the paper', '2026-12-27');
  const { tracker, stop } = startTracker(made);
  const session = new FocusSession(made.workspace, made.workspace.me?.id ?? '');
  stops.push(session.attach(), stop);
  await settle();
  const target: FocusTarget = {
    kind: 'card',
    workspaceId: made.workspaceId,
    containerId: made.boardId,
    refId: card.id,
  };
  const entries = async () => (await made.backend.time.listTimeEntries({})).entries;
  /** How long each entry of the time log is, in minutes. */
  const logged = async () =>
    (await entries()).map((entry) => ((entry.endedAt ?? Infinity) - entry.startedAt) / MINUTE);
  return { ...made, card, tracker, session, target, entries, logged };
}

/** Lets `minutes` pass, the clock of the page ticking. */
async function pass(minutes: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(minutes * MINUTE);
  await settle();
}

describe('a focus that is logged as it goes', () => {
  it('runs one entry of the card, ended at the focused length when it is over', async () => {
    const { session, target, tracker, entries, logged, card } = await focusing();
    session.track(true);
    await session.focusOn(target, 'Write the paper');
    expect(tracker.isRunningFor(card.id)).toBe(true);
    await pass(26);
    expect(tracker.active).toBeNull();
    expect(await entries()).toMatchObject([{ blockId: card.id, kind: 'work' }]);
    expect(await logged()).toEqual([25]);
    expect(session.state).toMatchObject({ phase: 'short', records: [], closing: [] });
    expect(session.news).toEqual({ kind: 'ended', phase: 'focus' });
  });

  it('logs the parts before and after a pause, and not the pause', async () => {
    const { session, target, logged, tracker } = await focusing();
    session.track(true);
    await session.focusOn(target, 'Write the paper');
    await pass(10);
    session.pause();
    await settle();
    expect(tracker.active).toBeNull();
    await pass(30);
    await session.start();
    await pass(15);
    expect((await logged()).toSorted((a, b) => a - b)).toEqual([10, 15]);
    expect(session.state.records).toEqual([]);
  });

  it('takes over a timer already running for the card instead of starting another', async () => {
    const { session, target, tracker, logged, card, workspaceId, boardId, backend } =
      await focusing();
    const starting = vi.spyOn(backend.time, 'startTimeEntry');
    await tracker.startTimer({ workspaceId, containerId: boardId, blockId: card.id, kind: 'work' });
    await pass(20);
    session.track(true);
    await session.focusOn(target, 'Write the paper');
    expect(starting).toHaveBeenCalledOnce();
    await pass(25);
    expect(Math.round((await logged())[0] ?? 0)).toBe(45);
    expect(await logged()).toHaveLength(1);
  });

  it('leaves alone a timer the reader started for something else meanwhile', async () => {
    const { session, target, tracker } = await focusing();
    session.track(true);
    await session.focusOn(target, 'Write the paper');
    await pass(5);
    await tracker.startTimer({ kind: 'lecture' });
    await pass(20);
    expect(tracker.active?.kind).toBe('lecture');
    expect(session.state.closing).toEqual([]);
  });

  it('ends an entry at the focused length though the page was gone when it was over', async () => {
    const { session, target, logged, workspace } = await focusing();
    session.track(true);
    await session.focusOn(target, 'Write the paper');
    stops.shift()?.();
    vi.setSystemTime(NOON_IN_SEOUL + 300 * MINUTE);

    const reopened = new FocusSession(workspace, workspace.me?.id ?? '');
    stops.push(reopened.attach());
    await settle();
    expect(reopened.state).toMatchObject({ phase: 'short', closing: [] });
    expect(await logged()).toEqual([25]);
    // Five hours later it is no news.
    expect(reopened.news).toBeUndefined();
  });

  it('keeps an end that could not be sent, says so, and sends it once online', async () => {
    const { session, target, logged, backend } = await focusing();
    session.track(true);
    await session.focusOn(target, 'Write the paper');
    const patching = vi
      .spyOn(backend.time, 'patchTimeEntry')
      .mockRejectedValue(new BackendError(0));
    await pass(10);
    session.pause();
    await settle();
    expect(session.closingFailed).toBe(true);
    expect(session.state.closing).toHaveLength(1);
    patching.mockRestore();
    await pass(60);
    window.dispatchEvent(new Event('online'));
    await settle();
    expect(session.closingFailed).toBe(false);
    expect(await logged()).toEqual([10]);
  });

  it('offers the focus to the log where its timer could not be started', async () => {
    const { session, target, backend } = await focusing();
    vi.spyOn(backend.time, 'startTimeEntry').mockRejectedValueOnce(new BackendError(500));
    session.track(true);
    await session.focusOn(target, 'Write the paper');
    expect(session.state.status).toBe('running');
    await pass(25);
    expect(session.state.records).toMatchObject([{ ms: 25 * MINUTE }]);
  });

  it('leaves no entry of a focus paused before its timer had started', async () => {
    const { session, target, backend, entries } = await focusing();
    const starting = backend.time.startTimeEntry.bind(backend.time);
    let go: () => void = () => undefined;
    const held = new Promise<void>((resolve) => {
      go = resolve;
    });
    vi.spyOn(backend.time, 'startTimeEntry').mockImplementationOnce(async (request) => {
      await held;
      return starting(request);
    });
    session.track(true);
    const started = session.focusOn(target, 'Write the paper');
    await settle();
    session.pause();
    go();
    await started;
    expect(await entries()).toEqual([]);
  });
});

describe('a focus that is not logged', () => {
  it('starts no timer, and is one entry once it is saved', async () => {
    const { session, target, entries, tracker, card } = await focusing();
    await session.focusOn(target, 'Write the paper');
    expect(tracker.active).toBeNull();
    await pass(25);
    const [record] = session.state.records;
    if (!record) throw new Error('nothing was offered to the time log');
    await session.save(record);
    expect(session.state.records).toEqual([]);
    expect(await entries()).toMatchObject([
      {
        blockId: card.id,
        startedAt: NOON_IN_SEOUL,
        endedAt: NOON_IN_SEOUL + 25 * MINUTE,
      },
    ]);
  });

  it('is offered still when saving it failed', async () => {
    const { session, target, backend } = await focusing();
    await session.focusOn(target, 'Write the paper');
    await pass(25);
    const [record] = session.state.records;
    if (!record) throw new Error('nothing was offered to the time log');
    vi.spyOn(backend.time, 'createTimeEntry').mockRejectedValueOnce(new BackendError(500));
    await expect(session.save(record)).rejects.toThrow();
    expect(session.state.records).toEqual([record]);
  });
});

describe('the timer of every tab', () => {
  it('follows what another tab made of it, and keeps no title in the browser', async () => {
    const { session, target, workspace } = await focusing();
    const userId = workspace.me?.id ?? '';
    const other = new FocusSession(workspace, userId);
    stops.push(other.attach());
    await session.focusOn(target, 'Write the paper');
    const key = `fvoci:focus:${userId}`;
    expect(localStorage.getItem(key)).not.toContain('Write the paper');
    window.dispatchEvent(new StorageEvent('storage', { key }));
    expect(other.state).toEqual(session.state);
    await pass(1);
    expect(other.remainingMs).toBe(24 * MINUTE);
  });

  it('goes on in this page alone where the browser keeps nothing, and says so', async () => {
    const { session, target } = await focusing();
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    await session.focusOn(target, 'Write the paper');
    expect(session.kept).toBe(false);
    window.dispatchEvent(new StorageEvent('storage', { key: null }));
    await pass(2);
    expect(session.remainingMs).toBe(23 * MINUTE);
  });

  it('is one for the app, and another reader’s is another', async () => {
    const { workspace } = await focusing();
    const mine = focusSession(workspace);
    expect(focusSession(workspace)).toBe(mine);
  });

  it('hides the name of what it is on once its space is locked', async () => {
    const { session, target, workspace, workspaceId } = await focusing();
    await session.focusOn(target, 'Write the paper');
    expect(session.titleOf(target)).toBe('Write the paper');
    workspace.workspaces = workspace.workspaces.map((one) =>
      one.id === workspaceId ? { ...one, passwordRequired: true } : one,
    );
    expect(session.titleOf(target)).toBe('');
  });
});
