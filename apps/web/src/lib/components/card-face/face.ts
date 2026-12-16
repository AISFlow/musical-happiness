/** What the face of a card shows of its properties. */
import type { Card, PropertyTemplate } from '$lib/logic/wire.ts';

/** The kinds whose value comes from the card itself, or that say something even when empty. */
const ALWAYS_SHOWN: ReadonlySet<string> = new Set([
  'checkbox',
  'createdBy',
  'createdTime',
  'updatedBy',
  'updatedTime',
]);

/** Whether a property has something to show on a card: an empty value takes no line. */
export function hasFaceValue(card: Card, template: PropertyTemplate): boolean {
  // A relation is a row of links to other cards: the card detail and the table show it.
  if (template.type === 'relation') return false;
  if (ALWAYS_SHOWN.has(template.type)) return true;
  const value = card.fields.properties[template.id];
  if (value === undefined || value === '') return false;
  return !Array.isArray(value) || value.length > 0;
}

/** Pre-filters `templates` to those enabled by `shownProperties`, preserving board order. */
export function shownTemplatesOf(
  templates: readonly PropertyTemplate[],
  shownProperties: readonly string[],
): PropertyTemplate[] {
  if (shownProperties.length === 0 || templates.length === 0) return [];
  const shown = new Set(shownProperties);
  return templates.filter((template) => shown.has(template.id));
}

/** Resolves the board's due-date property id (or the first date property) in a single pass. */
export function dueDateIdOf(
  templates: readonly PropertyTemplate[],
  dueDatePropertyId?: string | null,
): string | undefined {
  let firstDateId: string | undefined;
  for (const template of templates) {
    if (template.type !== 'date' || template.id === '') continue;
    if (template.id === dueDatePropertyId) return template.id;
    firstDateId ??= template.id;
  }
  return firstDateId;
}

/**
 * The properties a card shows on its face: those the view turned on, in the
 * board's order of its properties (which the reader can change), less those
 * the card has no value for. An identifier that is no property of the board
 * (a deleted one, the title) is nothing to show.
 */
export function faceProperties(
  card: Card,
  templates: readonly PropertyTemplate[],
  shownProperties: readonly string[],
  shownTemplates?: readonly PropertyTemplate[],
): PropertyTemplate[] {
  const candidates = shownTemplates ?? shownTemplatesOf(templates, shownProperties);
  return candidates.filter((template) => hasFaceValue(card, template));
}
