/** The boards a goal is linked to, as their cards are counted (features/goals/linked-boards.svelte.ts). */
import { expect, it } from 'vitest';

import { LINKED_CARDS, LinkedBoards } from '$lib/features/goals/linked-boards.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { settle } from '../../state/support.ts';
import { BOARD, byHand, card, CARDS, DAY } from './support.ts';

/** The boards as the page keeps them, their cards answered by hand. */
function linkedByHand() {
  const { cards, ...hand } = byHand();
  const container = (id: string) => Promise.resolve({ ...BOARD, id });
  const workspace = { backend: { container, cards } } as unknown as Workspace;
  return { ...hand, linked: new LinkedBoards(workspace) };
}

it('are those of the last reading, whichever is answered last', async () => {
  const { answers, linked } = linkedByHand();
  const [first, second] = [linked.read(['b1'], DAY), linked.read(['b1'], DAY)];
  answers[1]?.([card('2026-12-20')]);
  await second;
  answers[0]?.(CARDS);
  await first;
  expect(linked.status).toBe('ready');
  expect(linked.boards).toMatchObject([{ total: 1, done: 0 }]);
});

it('are gone at once when none counts them, and in no draft until counted anew', async () => {
  const { answers, bounds, linked } = linkedByHand();
  const both = linked.read(['b1', 'b2'], DAY);
  answers[0]?.(CARDS);
  await settle();
  answers[1]?.(CARDS);
  await both;
  expect(linked.settled.map(({ id }) => id)).toEqual(['b1', 'b2']);
  void linked.read(['b2'], DAY);
  expect(linked.boards.map(({ id }) => id)).toEqual(['b2']);
  expect(linked.settled).toEqual([]);
  void linked.read([], DAY);
  expect([linked.boards, linked.status]).toEqual([[], 'ready']);
  expect(bounds.at(-1)?.signal.aborted).toBe(true);
});

it('are read up to a number of cards in all, and drafted from only when counted whole', async () => {
  const { answers, bounds, linked } = linkedByHand();
  const reading = linked.read(['b1', 'b2', 'b3'], DAY);
  answers[0]?.(CARDS);
  await settle();
  const room = LINKED_CARDS - CARDS.length;
  expect(bounds.map(({ limit }) => limit)).toEqual([LINKED_CARDS + 1, room + 1]);
  answers[1]?.(Array.from({ length: room + 1 }, () => card('2026-12-20')));
  await reading;
  expect(bounds).toHaveLength(2);
  expect(linked).toMatchObject({ partial: true, status: 'ready', settled: [] });
  expect(linked.boards.map(({ id }) => id)).toEqual(['b1']);
});
