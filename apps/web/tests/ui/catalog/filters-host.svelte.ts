import { NO_FILTERS, type CatalogFilters } from '$lib/features/catalog/catalog.ts';

/** The filters of a catalog as its page holds them: a component bound to them follows a change. */
export function filtersHost(): CatalogFilters {
  const filters = $state<CatalogFilters>({ ...NO_FILTERS });
  return filters;
}
