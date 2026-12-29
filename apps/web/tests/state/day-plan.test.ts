/** The plan of a day while two tabs change it: neither writes over what the other has just kept. */
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { DayPlan } from '$lib/features/today/day-plan.svelte.ts';
import { calendarDate } from '$lib/logic/dates.ts';
import { blockKey, placeBlock, removeBlock, type TimeBlock } from '$lib/logic/today-time-blocks.ts';

const PLACE = { userId: 'u', workspaceId: 'w', date: calendarDate(2026, 12, 27) };

const block = (refId: string, startMin: number): TimeBlock => ({
  kind: 'card',
  refId,
  startMin,
  durationMin: 30,
});
const add = (plan: DayPlan, refId: string, startMin: number): void => {
  plan.change((blocks) => placeBlock(blocks, block(refId, startMin)));
};
const planned = (plan: DayPlan): string[] => plan.blocks.map((one) => one.refId);
/** What a tab opened now would show. */
const kept = (): string[] => planned(new DayPlan(PLACE));

beforeEach(() => {
  localStorage.clear();
});
afterEach(() => {
  vi.restoreAllMocks();
});

it('adds to what another tab has just kept, before the browser tells of it', () => {
  const [here, there] = [new DayPlan(PLACE), new DayPlan(PLACE)];
  add(there, 'paper', 540);
  add(here, 'email', 600);
  expect(planned(here)).toEqual(['paper', 'email']);
  expect(kept()).toEqual(['paper', 'email']);
});

it('brings back nothing that another tab has just taken off, to the last of it', () => {
  const here = new DayPlan(PLACE);
  add(here, 'paper', 540);
  new DayPlan(PLACE).change((blocks) => removeBlock(blocks, blockKey(block('paper', 540))));
  expect(kept()).toEqual([]);
  add(here, 'email', 600);
  expect(kept()).toEqual(['email']);
});

it('writes nothing where the edit changes nothing', () => {
  const here = new DayPlan(PLACE);
  add(here, 'paper', 540);
  const written = vi.spyOn(Storage.prototype, 'setItem');
  const before = here.blocks;
  here.change((blocks) => blocks);
  expect(here.blocks).toBe(before);
  expect(written).not.toHaveBeenCalled();
});

it.each([
  ['the plan', () => vi.spyOn(Storage.prototype, 'getItem')],
  ['the storage itself', () => vi.spyOn(globalThis, 'localStorage', 'get')],
])('goes on from the plan it shows where %s cannot be read any more', (_what, spied) => {
  const here = new DayPlan(PLACE);
  add(here, 'paper', 540);
  spied().mockImplementation(() => {
    throw new DOMException('blocked', 'SecurityError');
  });
  add(here, 'email', 600);
  expect(planned(here)).toEqual(['paper', 'email']);
});

it('leaves another tab’s plan be once this one is not kept', () => {
  const here = new DayPlan(PLACE);
  const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('full', 'QuotaExceededError');
  });
  add(here, 'paper', 540);
  expect(here.kept).toBe(false);
  full.mockRestore();
  add(new DayPlan(PLACE), 'email', 600);
  full.mockImplementation(() => {
    throw new DOMException('full', 'QuotaExceededError');
  });
  add(here, 'report', 660);
  expect(planned(here)).toEqual(['paper', 'report']);
});
