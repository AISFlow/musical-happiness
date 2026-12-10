/** The search box of a view: which cards mention the text. */
import { cardNumberOf, formatCardKey, parseCardKeyQuery } from './card-numbers.ts';
import { foldCase } from './text.ts';
import { cardProperties, plainPropertyValue, type Card, type PropertyTemplate } from './wire.ts';

/**
 * The cards whose title, unique card key (`LAB-42` / `#LAB-42`), card number (`12` / `#12`),
 * or one of whose property values contains the text, without regard to case (see `foldCase`).
 */
export function searchFilterCards(
  cards: readonly Card[],
  templates: readonly PropertyTemplate[],
  searchText: string,
  boardPrefix?: string | null,
): Card[] {
  const needle = foldCase(searchText);
  if (!needle) return cards.slice();
  const numbered = cardNumberOf(searchText);
  const keyQuery = parseCardKeyQuery(searchText);
  const mentions = (text: string | undefined): boolean =>
    text !== undefined && foldCase(text).includes(needle);

  return cards.filter((card) => {
    if (mentions(card.title)) return true;
    if (numbered !== undefined && card.number === numbered) return true;
    const key = card.cardKey ?? formatCardKey(boardPrefix, card.number);
    if (key) {
      if (keyQuery) {
        const expectedPrefix = `${keyQuery.prefix}-`;
        if (keyQuery.number !== undefined) {
          if (key.toUpperCase() === `${expectedPrefix}${String(keyQuery.number)}`) return true;
        } else if (key.toUpperCase().startsWith(expectedPrefix)) {
          return true;
        }
      } else if (mentions(key)) {
        return true;
      }
    }

    for (const [propertyId, value] of Object.entries(cardProperties(card))) {
      const template = templates.find((candidate) => candidate.id === propertyId);
      // A stored value can be null; the type only says what the editors write.
      // Dates have no text to search, and a relation only names cards by identifier.
      if (!template || !(value as typeof value | null)) continue;
      if (template.type === 'date' || template.type === 'relation') continue;
      const plain = plainPropertyValue(value) ?? [];
      const items = Array.isArray(plain) ? plain : [plain];
      const isOption = template.type === 'select' || template.type === 'multiSelect';
      const texts = isOption
        ? items.map((id) => template.options.find((option) => option.id === id)?.label)
        : items;
      if (texts.some(mentions)) return true;
    }
    return false;
  });
}
