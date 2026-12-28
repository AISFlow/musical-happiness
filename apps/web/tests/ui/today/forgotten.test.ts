/**
 * What the hub of today keeps in this browser, a plan of the day and the focus timer, goes as its
 * reader signs out, every reader's of this browser with it, or as their account is deleted.
 */
import { beforeEach, expect, it } from 'vitest';

import { DayPlan } from '$lib/features/today/day-plan.svelte.ts';
import { focusSession } from '$lib/features/today/focus-session.svelte.ts';
import { calendarDate } from '$lib/logic/dates.ts';

import { forgetUnscoped, forgetUser } from '../../../src/app/last-workspace.ts';
import { makeToday } from './support.ts';

beforeEach(() => {
  localStorage.clear();
});

it.each([
  ['signing out', forgetUnscoped, []],
  // An account whose identifier begins as the one deleted does is another's.
  ['deleting the account', forgetUser, ['day-plan', 'focus']],
] as const)('is forgotten on %s', async (_name, forget, left) => {
  const { workspace, workspaceId, boardId, addCard } = await makeToday();
  const userId = workspace.me?.id ?? '';
  const { id } = await addCard('Paper', '2026-12-27');
  const plan = new DayPlan({ userId, workspaceId, date: calendarDate(2026, 12, 27) });
  plan.change(() => [{ kind: 'card', refId: id, startMin: 540, durationMin: 30 }]);
  focusSession(workspace)?.aim({ kind: 'card', workspaceId, containerId: boardId, refId: id });
  const kept = (): string[] =>
    Object.keys(localStorage).filter((key) => /^fvoci:(day-plan|focus):/.test(key));
  expect(kept()).toHaveLength(2);
  for (const key of kept()) localStorage.setItem(key.replace(userId, `${userId}0`), '{}');

  forget(userId);
  expect(
    kept()
      .map((key) => key.split(':')[1])
      .toSorted(),
  ).toEqual(left);
});
