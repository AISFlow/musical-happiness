/**
 * What the server would compute of the roadmap's rollup and formula (`seed-board.ts`),
 * from the cards as they are in the story's world: a number changed in the table changes
 * what follows from it, as it does in the app. There is no evaluator here: it answers for
 * those two as they are seeded, shows nothing for one that was changed, and refuses every
 * other formula.
 */
import type { ComputedCards, ComputedValue } from '$lib/logic/computed.svelte.ts';
import { relationCardIds } from '$lib/logic/relations.ts';
import { cardProperty, type Card, type PropertyTemplate } from '$lib/logic/wire.ts';
import type { Computed } from '$lib/state/computed-types.ts';
import type { World } from '$lib/state/memory/world.ts';

import { STORY_BOARD_ID, STORY_EFFORT_IDS } from './ids.ts';

const { effort, upstream, lead } = STORY_EFFORT_IDS;

/** The formula of the lead time, by the names of the two properties it adds. */
export const leadTimeFormula = (own: string, before: string): string =>
  `prop("${own}") + coalesce(prop("${before}"), 0)`;

const number = (value: number): ComputedValue => ({ type: 'number', value });

/** The number a text begins with, as the server reads one: `12 days` is 12. */
function leadingNumber(typed: unknown): number | undefined {
  const value = typeof typed === 'string' ? Number.parseFloat(typed) : Number.NaN;
  return Number.isFinite(value) ? value : undefined;
}

function propertiesOf(world: World): readonly PropertyTemplate[] {
  const board = world.containers.get(STORY_BOARD_ID);
  return board?.kind === 'board' ? board.cardProperties : [];
}

/** Whether `formula` is the lead time's, by what its two properties are called now. */
function isLeadTime(formula: string | null | undefined, all: readonly PropertyTemplate[]): boolean {
  const nameOf = (id: string): string => all.find((one) => one.id === id)?.name ?? '';
  return formula?.trim() === leadTimeFormula(nameOf(effort), nameOf(upstream));
}

/** Whether the rollup still adds the effort of the cards before a card. */
function sumsBefore({ rollup }: PropertyTemplate): boolean {
  return (
    rollup?.source === 'relation' &&
    rollup.relationPropertyId === 'before' &&
    rollup.aggregate === 'sum' &&
    rollup.propertyId === effort
  );
}

function roadmapValues(world: World): ComputedCards {
  const all = propertiesOf(world);
  const rollup = all.find((one) => one.id === upstream);
  if (!rollup || !sumsBefore(rollup)) return {};
  const cards = [...world.blocks.values()].filter(
    (block): block is typeof block & Card =>
      block.type === 'card' && block.containerId === STORY_BOARD_ID,
  );
  const efforts = new Map(
    cards.map((card) => [card.id, leadingNumber(cardProperty(card, effort))]),
  );
  return Object.fromEntries(
    cards.map((card) => {
      const own = efforts.get(card.id);
      const before = relationCardIds(cardProperty(card, 'before'))
        .map((id) => efforts.get(id))
        .filter((days) => days !== undefined);
      const sum = before.reduce((total, days) => total + days, 0);
      return [
        card.id,
        {
          // As the server has it: a sum of nothing is empty, and so is what adds to nothing.
          ...(before.length > 0 ? { [upstream]: number(sum) } : {}),
          ...(own === undefined ? {} : { [lead]: number(own + sum) }),
        },
      ];
    }),
  );
}

export function createStoryComputed(world: World): Computed {
  return {
    values: (_workspaceId, boardId) => {
      if (boardId !== STORY_BOARD_ID) return Promise.resolve({});
      const all = propertiesOf(world);
      const values = roadmapValues(world);
      if (isLeadTime(all.find((one) => one.id === lead)?.formula, all)) {
        return Promise.resolve(values);
      }
      const others = Object.entries(values).map(([cardId, { [lead]: _gone, ...rest }]) => [
        cardId,
        rest,
      ]);
      return Promise.resolve(Object.fromEntries(others) as ComputedCards);
    },
    preview: (_workspaceId, boardId, formula) => {
      if (boardId !== STORY_BOARD_ID || !isLeadTime(formula, propertiesOf(world))) {
        // At the end of what is written, where the server finds that `1 +` breaks off.
        const at = Array.from(formula).length;
        return Promise.resolve({ error: { kind: 'syntax', at }, values: {} });
      }
      const values = Object.entries(roadmapValues(world)).flatMap(([cardId, { [lead]: value }]) =>
        value ? [[cardId, value] as const] : [],
      );
      return Promise.resolve({ valueType: 'number', values: Object.fromEntries(values) });
    },
  };
}
