/**
 * What the hub of today keeps in this browser, a plan of the day and the focus timer: it is the
 * only copy, so it outlives a session that ends by itself, and goes as its reader signs out, as
 * someone else signs in, and with a deleted account. Before signing out, the entry of the time log
 * that a focus under way runs is ended.
 */
import { render } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { DayPlan } from '$lib/features/today/day-plan.svelte.ts';
import { focusSession } from '$lib/features/today/focus-session.svelte.ts';
import { calendarDate } from '$lib/logic/dates.ts';
import { BackendError, type Account } from '$lib/state/backend.ts';

import App from '../../../src/app/App.svelte';
import * as backends from '../../../src/app/backend.ts';
import {
  endFocus,
  forgetTodayKept,
  forgetUnscoped,
  forgetUser,
} from '../../../src/app/last-workspace.ts';
import { Router } from '../../../src/app/router.svelte.ts';
import { makeFocus, makeToday, pass, stopClock } from './support.ts';

/** What the app gives its shell, which is not drawn here. */
let shell: { onSignOut: () => void } | undefined;
vi.mock('../../../src/app/WorkspaceShellHost.svelte', () => ({
  default: (_anchor: unknown, props: { onSignOut: () => void }) => {
    shell = props;
  },
}));

const stops: (() => void)[] = [];

beforeEach(() => {
  localStorage.clear();
});

afterEach(() => {
  for (const stop of stops.splice(0)) stop();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const MINE = ['day-plan:me', 'focus:me'];
// An identifier that begins as the reader's does is another's.
const THEIRS = ['day-plan:me0', 'focus:me0'];

it.each([
  ['stays when a session ends by itself', forgetUnscoped, [...MINE, ...THEIRS]],
  [
    'goes as its reader signs out, with every reader’s',
    () => {
      forgetTodayKept();
    },
    [],
  ],
  ['goes as someone else signs in, who keeps their own', forgetTodayKept, MINE],
  ['goes with a deleted account, and no other’s with it', forgetUser, THEIRS],
] as const)('%s', async (_name, forget, left) => {
  const { workspace, workspaceId, boardId, addCard } = await makeToday();
  const userId = workspace.me?.id ?? '';
  const { id } = await addCard('Paper', '2026-12-27');
  const plan = new DayPlan({ userId, workspaceId, date: calendarDate(2026, 12, 27) });
  plan.change(() => [{ kind: 'card', refId: id, startMin: 540, durationMin: 30 }]);
  focusSession(workspace)?.aim({ kind: 'card', workspaceId, containerId: boardId, refId: id });
  const kept = (): string[] =>
    Object.keys(localStorage)
      .filter((key) => /^fvoci:(day-plan|focus):/.test(key))
      .map((key) => key.replace(userId, 'me').split(':').slice(1, 3).join(':'));
  for (const key of Object.keys(localStorage)) {
    localStorage.setItem(key.replace(userId, `${userId}0`), '{}');
  }
  expect(kept().toSorted()).toEqual([...MINE, ...THEIRS].toSorted());

  forget(userId);
  expect(kept().toSorted()).toEqual([...left].toSorted());
});

it('of a focus kept by another page, ends the entry before signing out, and lets a failure pass', async () => {
  stopClock({ ticks: true });
  const { workspace, session, target, logged, backend } = await makeFocus(stops);
  session.track(true);
  await session.focusOn(target, 'Write the paper');
  // This page's own timer has read nothing yet.
  stops.shift()?.();
  await pass(10);
  const patching = vi.spyOn(backend.time, 'patchTimeEntry');
  patching.mockRejectedValueOnce(new BackendError(0));
  await endFocus(workspace);
  expect(await logged()).toEqual([Infinity]);
  await endFocus(workspace);
  expect(await logged()).toEqual([10]);
  expect(focusSession(workspace)?.state).toMatchObject({ status: 'paused', closing: [] });
});

it('ends with the entry of the focus, then the session, then what is kept, on signing out', async () => {
  stopClock({ ticks: true });
  const { session, target, backend } = await makeFocus(stops);
  session.track(true);
  await session.focusOn(target, 'Write the paper');
  for (const stop of stops.splice(0)) stop();
  const kept = () => Object.keys(localStorage).filter((key) => key.startsWith('fvoci:focus:'));
  const ended: unknown[] = [];
  const patch = backend.time.patchTimeEntry.bind(backend.time);
  vi.spyOn(backend.time, 'patchTimeEntry').mockImplementation(async (...asked) => {
    const entry = await patch(...asked);
    ended.push(['entry', entry.endedAt !== null]);
    return entry;
  });
  const signOut = () => Promise.resolve(void ended.push(['session', kept().length]));
  vi.spyOn(backends, 'startBackend').mockResolvedValue({
    backend,
    account: { signOut } as unknown as Account,
    hangul: () => Promise.resolve(true),
  });
  const router = new Router('');
  const restart = vi.spyOn(router, 'restart').mockReturnValue();
  render(App, { router });
  await vi.waitFor(() => {
    expect(shell).toBeDefined();
  });
  shell?.onSignOut();
  await vi.waitFor(() => {
    expect(restart).toHaveBeenCalled();
  });
  expect(ended).toEqual([
    ['entry', true],
    ['session', 1],
  ]);
  expect(kept()).toEqual([]);
});
