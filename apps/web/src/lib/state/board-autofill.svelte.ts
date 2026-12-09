/**
 * Layer-2 (`state/`) helpers and Svelte context opener for Board DB AI Property
 * Autofill, shared cleanly across `features/ai`, `features/card`, `features/views`,
 * and `src/app/BoardPage.svelte` without cross-feature imports.
 */
import { getContext, setContext } from 'svelte';

import type { PropertyTemplate } from '$lib/logic/wire.ts';

import { AI_AUTOFILL_MAX_CARDS, type BoardAiAutofillResult } from './assistant.ts';
import type { BoardStore } from './board.svelte.ts';

const CONTEXT_KEY = Symbol('fvoci:board-autofill');

export interface BoardAutofillHost {
  readonly available: boolean;
  warm(): void;
}

/** Reactive bridge between `BoardPage`'s lazy autofill host and view/card triggers. */
export class BoardAutofillOpener {
  #host = $state.raw<BoardAutofillHost | undefined>(undefined);
  open = $state(false);
  cardIds = $state.raw<readonly string[]>([]);
  propertyId = $state<string | undefined>(undefined);

  get available(): boolean {
    return this.#host?.available === true;
  }

  attach(host: BoardAutofillHost): () => void {
    this.#host = host;
    return () => {
      if (this.#host === host) this.#host = undefined;
    };
  }

  warm(): void {
    this.#host?.warm();
  }

  launch(cardIds: readonly string[], propertyId?: string): void {
    if (!this.available) return;
    if (cardIds.length < 1 || cardIds.length > AI_AUTOFILL_MAX_CARDS) return;
    this.cardIds = [...cardIds];
    this.propertyId = propertyId;
    this.open = true;
  }
}

/** Registers a board autofill opener in Svelte context (called by `BoardPage.svelte`). */
export function provideBoardAutofillOpener(): BoardAutofillOpener {
  const opener = new BoardAutofillOpener();
  setContext(CONTEXT_KEY, opener);
  return opener;
}

/** Reads the board autofill opener provided by an ancestor `BoardPage`, if any. */
export function useBoardAutofillOpener(): BoardAutofillOpener | undefined {
  return getContext<BoardAutofillOpener | undefined>(CONTEXT_KEY);
}

/** Returns board properties eligible for AI autofill (`text` or non-empty `multiSelect`). */
export function autofillableProperties(templates: readonly PropertyTemplate[]): PropertyTemplate[] {
  return templates.filter((template) => isAutofillableProperty(template));
}

/** Whether a single property template can be autofilled with AI. */
export function isAutofillableProperty(template: PropertyTemplate): boolean {
  return (
    template.type === 'text' || (template.type === 'multiSelect' && template.options.length > 0)
  );
}

/** What each of `cardIds` holds of `propertyId` now, as text to compare. */
export function autofillValuesOf(
  board: BoardStore,
  cardIds: readonly string[],
  propertyId: string,
): Readonly<Record<string, string>> {
  const values = Object.create(null) as Record<string, string>;
  for (const card of board.cards) {
    if (cardIds.includes(card.id)) {
      values[card.id] = JSON.stringify(card.fields.properties[propertyId] ?? null);
    }
  }
  return values;
}

/**
 * Whether each of `cardIds` now holds something other than it held when its run began
 * (`before`, from {@link autofillValuesOf}): after a run was stopped, what a commit already
 * under way wrote, as its change events bring it.
 */
export function autofillWrittenSince(
  board: BoardStore,
  cardIds: readonly string[],
  propertyId: string,
  before: Readonly<Record<string, string>>,
): { cardId: string; written: boolean }[] {
  const now = autofillValuesOf(board, cardIds, propertyId);
  return cardIds.map((cardId) => ({
    cardId,
    written: now[cardId] !== undefined && now[cardId] !== before[cardId],
  }));
}

/**
 * Applies committed AI autofill values onto the board store at once, to the cards that
 * still hold what they held when the run began (`before`, from {@link autofillValuesOf}):
 * a card that changed meanwhile — the commit's own change event, a collaborator's newer
 * edit, or one of this user's — keeps what it has, the change events being newer than this
 * answer.
 */
export function applyAutofillResult(
  board: BoardStore,
  result: BoardAiAutofillResult,
  before: Readonly<Record<string, string>>,
): void {
  const updates = Object.create(null) as Record<string, string | string[]>;
  let count = 0;
  for (const item of result.items) {
    if (item.status === 'updated' && item.value !== null) {
      updates[item.cardId] = item.value;
      count += 1;
    }
  }
  if (count === 0) return;
  board.cards = board.cards.map((card) => {
    const nextValue = updates[card.id];
    if (nextValue === undefined) return card;
    const now = JSON.stringify(card.fields.properties[result.propertyId] ?? null);
    if (now !== before[card.id]) return card;
    return {
      ...card,
      fields: {
        ...card.fields,
        properties: { ...card.fields.properties, [result.propertyId]: nextValue },
      },
    };
  });
}
