/**
 * What the small face of a card on a canvas shows beside its title: a chip or
 * two of its options, when it is due, and who it is for. Of the properties the
 * view shows on its cards, or of all where it shows none.
 */
import { dueDateIdOf, faceProperties } from '$lib/components/card-face/face.ts';
import type { Card, PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

const CHIPS_MAX = 2;
const PEOPLE_MAX = 3;

export interface CardParts {
  readonly chips: readonly { id: string; name: string; color: string }[];
  readonly due: PropertyTemplate | undefined;
  /** The identifiers of who the card is for. */
  readonly people: readonly string[];
}

function valuesOf(card: Card, template: PropertyTemplate): string[] {
  return [card.fields.properties[template.id] ?? []]
    .flat()
    .filter((value): value is string => typeof value === 'string' && value !== '');
}

export function cardParts(
  card: Card,
  board: BoardStore,
  shownProperties: readonly string[],
): CardParts {
  const templates = board.board?.cardProperties ?? [];
  const asked = faceProperties(card, templates, shownProperties);
  const shown =
    asked.length > 0
      ? asked
      : faceProperties(
          card,
          templates,
          templates.map(({ id }) => id),
        );
  const dueId = dueDateIdOf(templates, board.board?.dueDatePropertyId);
  return {
    chips: shown
      .filter(({ type }) => type === 'select' || type === 'multiSelect')
      .flatMap((template) => {
        const values = valuesOf(card, template);
        return template.options
          .filter((option) => values.includes(option.id))
          .map(({ id, label, color }) => ({ id: `${template.id}:${id}`, name: label, color }));
      })
      .slice(0, CHIPS_MAX),
    due: shown.find(({ id }) => id === dueId),
    people: shown
      .filter(({ type }) => type === 'person' || type === 'multiPerson')
      .flatMap((template) => valuesOf(card, template))
      .slice(0, PEOPLE_MAX),
  };
}
