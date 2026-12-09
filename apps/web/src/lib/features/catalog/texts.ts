/** The names the catalog screens give what the server names by a word. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CatalogCategory } from '$lib/state/catalog-types.ts';

const CATEGORY_NAMES: Readonly<Record<CatalogCategory, () => string>> = {
  dining: () => m.catalog_category_dining(),
  cafe_drink: () => m.catalog_category_cafe_drink(),
  book: () => m.catalog_category_book(),
  film: () => m.catalog_category_film(),
  exhibition: () => m.catalog_category_exhibition(),
  other: () => m.catalog_category_other(),
};

export function categoryName(category: CatalogCategory): string {
  return CATEGORY_NAMES[category]();
}
