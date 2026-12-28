/**
 * What the server would compute of the roadmap's rollup and formula (`seed-board.ts`),
 * from the cards as they are in the story's world: a number changed in the table changes
 * what follows from it, as it does in the app. It reads those two properties and no other
 * formula: there is no evaluator here.
 */
import type { ComputedCards, ComputedValue } from '$lib/logic/computed.svelte.ts';
import { relationCardIds } from '$lib/logic/relations.ts';
import { cardProperty, type Card } from '$lib/logic/wire.ts';
import type { Computed } from '$lib/state/computed-types.ts';
import type { World } from '$lib/state/memory/world.ts';

import { STORY_BOARD_ID, STORY_EFFORT_IDS } from './ids.ts';

const number = (value: number): ComputedValue => ({ type: 'number', value });

function roadmapValues(cards: readonly Card[]): ComputedCards {
  const effortOf = (card: Card | undefined): number | undefined => {
    const typed = card && cardProperty(card, STORY_EFFORT_IDS.effort);
    if (typeof typed !== 'string' || typed.trim() === '') return undefined;
    const days = Number(typed);
    return Number.isNaN(days) ? undefined : days;
  };
  const byId = new Map(cards.map((card) => [card.id, card]));
  return Object.fromEntries(
    cards.map((card) => {
      const own = effortOf(card);
      const before = relationCardIds(cardProperty(card, 'before'))
        .map((id) => effortOf(byId.get(id)))
        .filter((days) => days !== undefined);
      const upstream = before.reduce((sum, days) => sum + days, 0);
      return [
        card.id,
        {
          // As the server has it: a sum of nothing is empty, and so is what adds to nothing.
          ...(before.length > 0 ? { [STORY_EFFORT_IDS.upstream]: number(upstream) } : {}),
          ...(own === undefined ? {} : { [STORY_EFFORT_IDS.lead]: number(own + upstream) }),
        },
      ];
    }),
  );
}

export function createStoryComputed(world: World): Computed {
  return {
    values: (_workspaceId, boardId) => {
      if (boardId !== STORY_BOARD_ID) return Promise.resolve({});
      const cards = [...world.blocks.values()].filter(
        (block): block is typeof block & Card =>
          block.type === 'card' && block.containerId === boardId,
      );
      return Promise.resolve(roadmapValues(cards));
    },
    preview: () => Promise.resolve({ valueType: 'number', values: {} }),
  };
}
