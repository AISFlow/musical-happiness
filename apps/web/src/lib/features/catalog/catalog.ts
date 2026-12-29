/**
 * What the catalog screens work out without asking anybody: the stars of a rating, the
 * filters as the server reads them, the order of the entries, the tags a field holds, what a
 * form changed of an entry, the map links of a place, and the bars of a recap.
 */
import { CATALOG } from '$lib/api/contract-bounds.ts';
import type {
  CatalogCategory,
  CatalogEntry,
  CatalogEntryQuery,
  CatalogRecap,
  CatalogTally,
  CreateCatalogEntryRequest,
  PatchCatalogEntryRequest,
} from '$lib/state/catalog-types.ts';

export const CATEGORIES: readonly CatalogCategory[] = [
  'dining',
  'cafe_drink',
  'book',
  'film',
  'exhibition',
  'other',
];

/** Default text icon when a catalog's maker chose none: empty so views render crisp SVG category icons. */
export const CATEGORY_ICONS: Readonly<Record<CatalogCategory, string>> = {
  dining: '',
  cafe_drink: '',
  book: '',
  film: '',
  exhibition: '',
  other: '',
};

export type CatalogView = 'gallery' | 'list' | 'map';

export const MAX_TAGS = CATALOG.entryMaxTags;
export const MAX_TAG_CHARS = CATALOG.entryTagMaxChars;
export const ONE_LINER_MAX = CATALOG.entryOneLinerMaxChars;
export const NOTES_MAX = CATALOG.entryNotesMaxChars;
export const TITLE_MAX = CATALOG.entryTitleMaxChars;
export const COVER_MAX_BYTES = CATALOG.coverMaxBytes;
/** How many entries a page asks for; the map asks for as many as a page holds. */
export const PAGE_SIZE = 48;
export const MAP_PAGE_SIZE = 500;
/**
 * The most entries read to sort them or to take them out: as many as one catalog may hold
 * (`CATALOG_MAX_ENTRIES`, crates/model/src/catalog.rs), in some twenty pages. A workspace may
 * hold fifty such catalogs, more than a page should keep.
 */
export const READ_MOST = 10_000;

/** The half stars from which an entry is one of the best: the quick filter's. */
export const TOP_RATED_HALF = 9;

/** The orders of the entries, as the choice lists them. */
export const CATALOG_SORTS = ['newest', 'rating', 'visited', 'name'] as const;
export type CatalogSort = (typeof CATALOG_SORTS)[number];
/** The order the server lists in, the latest day first: the only one read a page at a time. */
export const SERVER_SORT: CatalogSort = 'visited';

/**
 * `entries`, listed as the server does, in the order `sort`: the last recorded, the best
 * rated (those not rated last) or by name. Equals stay as the server has them.
 */
export function sortEntries(
  entries: readonly CatalogEntry[],
  sort: CatalogSort,
  locale: string,
): readonly CatalogEntry[] {
  switch (sort) {
    case 'visited':
      return entries;
    case 'newest':
      return [...entries].sort((a, b) => b.createdAt - a.createdAt);
    case 'rating':
      return [...entries].sort((a, b) => (b.ratingHalf ?? 0) - (a.ratingHalf ?? 0));
    case 'name': {
      const names = new Intl.Collator(locale, { numeric: true });
      return [...entries].sort((a, b) => names.compare(a.title, b.title));
    }
  }
}

/** The filters of the screen, as the reader set them. */
export interface CatalogFilters {
  q: string;
  /** Half stars, 1 to 10; 0 narrows nothing. */
  minRatingHalf: number;
  tag: string;
  /** A year, or 0 for every year. */
  year: number;
  placedOnly: boolean;
}

export const NO_FILTERS: CatalogFilters = {
  q: '',
  minRatingHalf: 0,
  tag: '',
  year: 0,
  placedOnly: false,
};

/** Whether any filter narrows the list. */
export function filtering(filters: CatalogFilters): boolean {
  return (
    filters.q.trim() !== '' ||
    filters.minRatingHalf > 0 ||
    filters.tag.trim() !== '' ||
    filters.year > 0 ||
    filters.placedOnly
  );
}

/** The tag the entries are narrowed to, as the server reads it and an entry has it; empty for none. */
export function tagOf(filters: CatalogFilters): string {
  return filters.tag.trim().replace(/^#+/u, '').normalize('NFC');
}

/** The query of a list of the catalog's entries (every catalog's without one). */
export function queryOf(
  catalogId: string | undefined,
  filters: CatalogFilters,
  view: CatalogView,
): CatalogEntryQuery {
  const map = view === 'map';
  return {
    catalogId,
    minRating: filters.minRatingHalf > 0 ? filters.minRatingHalf / 2 : undefined,
    tag: tagOf(filters) || undefined,
    year: filters.year > 0 ? filters.year : undefined,
    hasLocation: map || filters.placedOnly ? true : undefined,
    q: filters.q.trim() || undefined,
    limit: map ? MAP_PAGE_SIZE : PAGE_SIZE,
  };
}

/** A rating in stars, as text: `★★★★½` for nine half stars; empty for none. */
export function starsText(ratingHalf: number | null): string {
  if (ratingHalf === null || ratingHalf < 1) return '';
  const whole = Math.floor(ratingHalf / 2);
  return '★'.repeat(whole) + (ratingHalf % 2 === 1 ? '½' : '');
}

/** A rating as a number of stars, `4.5`. */
export function starsNumber(ratingHalf: number): string {
  return (ratingHalf / 2).toFixed(1);
}

/** The tags of a field: split at commas and spaces, without `#`, each once, at most ten. */
export function tagsOf(text: string): string[] {
  const tags: string[] = [];
  for (const raw of text.split(/[\s,]+/u)) {
    const tag = raw.replace(/^#+/u, '').normalize('NFC');
    if (tag === '' || Array.from(tag).length > MAX_TAG_CHARS || tags.includes(tag)) continue;
    tags.push(tag);
    if (tags.length === MAX_TAGS) break;
  }
  return tags;
}

/** How often each of `names` is there, the most often first and then by name; no blank one. */
export function talliesOf(names: readonly string[]): CatalogTally[] {
  const counts = new Map<string, number>();
  for (const name of names.map((one) => one.trim())) {
    if (name !== '') counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  return Array.from(counts, ([name, count]) => ({ name, count })).sort(
    (a, b) => b.count - a.count || (a.name < b.name ? -1 : 1),
  );
}

export interface TagCount {
  tag: string;
  count: number;
}

/** The `most` tags the most of `entries` have. */
export function topTags(entries: readonly CatalogEntry[], most = 8): TagCount[] {
  return talliesOf(entries.flatMap(({ tags }) => tags))
    .slice(0, most)
    .map(({ name, count }) => ({ tag: name, count }));
}

/** What the entry form holds. */
export interface EntryDraft {
  catalogId: string;
  title: string;
  subtitle: string;
  /** Half stars; 0 for no rating. */
  ratingHalf: number;
  oneLiner: string;
  notes: string;
  experiencedOn: string;
  tags: string;
  /** A map link or coordinates to read the place from; empty keeps the place. */
  locationText: string;
  /** Takes the place off the map, where no new one is given. */
  clearPlace: boolean;
  placeName: string;
  region: string;
}

export function draftOf(entry: CatalogEntry | undefined, catalogId: string): EntryDraft {
  return {
    catalogId: entry?.catalogId ?? catalogId,
    title: entry?.title ?? '',
    subtitle: entry?.subtitle ?? '',
    ratingHalf: entry?.ratingHalf ?? 0,
    oneLiner: entry?.oneLiner ?? '',
    notes: entry?.notes ?? '',
    experiencedOn: entry?.experiencedOn ?? '',
    tags: entry?.tags.join(', ') ?? '',
    locationText: '',
    clearPlace: false,
    placeName: entry?.placeName ?? '',
    region: entry?.region ?? '',
  };
}

/** The request that records what the form holds. */
export function createRequestOf(draft: EntryDraft): CreateCatalogEntryRequest {
  const request: CreateCatalogEntryRequest = {
    title: draft.title.trim(),
    subtitle: draft.subtitle.trim(),
    ratingHalf: draft.ratingHalf > 0 ? draft.ratingHalf : null,
    oneLiner: draft.oneLiner.trim(),
    notes: draft.notes,
    experiencedOn: draft.experiencedOn,
    tags: tagsOf(draft.tags),
    placeName: draft.placeName.trim(),
    region: draft.region.trim(),
  };
  if (draft.locationText.trim() !== '') request.locationText = draft.locationText.trim();
  return request;
}

/** The change of an entry the form makes: only what differs from the entry. */
export function patchRequestOf(entry: CatalogEntry, draft: EntryDraft): PatchCatalogEntryRequest {
  const made = createRequestOf(draft);
  const patch: PatchCatalogEntryRequest = {};
  if (made.title !== entry.title) patch.title = made.title;
  if (made.subtitle !== entry.subtitle) patch.subtitle = made.subtitle;
  if ((made.ratingHalf ?? null) !== entry.ratingHalf) patch.ratingHalf = made.ratingHalf ?? null;
  if (made.oneLiner !== entry.oneLiner) patch.oneLiner = made.oneLiner;
  if (made.notes !== entry.notes) patch.notes = made.notes;
  if (made.experiencedOn !== entry.experiencedOn) patch.experiencedOn = made.experiencedOn;
  const tags = made.tags ?? [];
  if (tags.join('\n') !== entry.tags.join('\n')) patch.tags = tags;
  if (made.placeName !== entry.placeName) patch.placeName = made.placeName;
  if (made.region !== entry.region) patch.region = made.region;
  if (made.locationText !== undefined) patch.locationText = made.locationText;
  else if (draft.clearPlace && placed(entry)) patch.locationText = '';
  return patch;
}

/** Whether the entry is on the map. */
export function placed(entry: CatalogEntry): entry is CatalogEntry & { lat: number; lng: number } {
  return entry.lat !== null && entry.lng !== null;
}

/** Whether the entry is in `region`, as the taste map tells regions apart; all are in none (``). */
export const isIn = (entry: CatalogEntry, region: string): boolean =>
  region === '' || entry.region.trim() === region;

/** The place's coordinates as a query: `37.5665,126.978`. */
function coordinates(lat: number, lng: number): string {
  return `${String(Number(lat.toFixed(6)))},${String(Number(lng.toFixed(6)))}`;
}

/** Google Maps at the entry's place, its name as what is looked for where it has one. */
export function googleMapsUrl(entry: CatalogEntry & { lat: number; lng: number }): string {
  const url = new URL('https://www.google.com/maps/search/');
  url.searchParams.set('api', '1');
  url.searchParams.set('query', coordinates(entry.lat, entry.lng));
  return url.toString();
}

/** Apple Maps at the entry's place, with the name of the place as its label. */
export function appleMapsUrl(entry: CatalogEntry & { lat: number; lng: number }): string {
  const url = new URL('https://maps.apple.com/');
  url.searchParams.set('ll', coordinates(entry.lat, entry.lng));
  url.searchParams.set('q', entry.placeName || entry.title);
  return url.toString();
}

/** Whether an entry matches the active catalog and filter query currently shown. */
export function matchesQuery(entry: CatalogEntry, query: CatalogEntryQuery): boolean {
  if (query.catalogId !== undefined && entry.catalogId !== query.catalogId) return false;
  if (
    query.minRating !== undefined &&
    (entry.ratingHalf === null || entry.ratingHalf < Math.round(query.minRating * 2))
  ) {
    return false;
  }
  if (query.tag !== undefined) {
    const wanted = query.tag.trim().replace(/^#+/u, '').normalize('NFC');
    if (wanted === '' || !entry.tags.includes(wanted)) return false;
  }
  if (query.year !== undefined && !entry.experiencedOn.startsWith(`${String(query.year)}-`)) {
    return false;
  }
  if (query.hasLocation === true && !placed(entry)) return false;
  if (query.hasLocation === false && placed(entry)) return false;
  if (query.q !== undefined) {
    const words = query.q.normalize('NFC').trim().toLowerCase().split(/\s+/u).filter(Boolean);
    if (words.length > 0) {
      const haystack = [entry.title, entry.subtitle, entry.oneLiner, entry.placeName, entry.region]
        .join('\n')
        .normalize('NFC')
        .toLowerCase();
      if (words.some((word) => !haystack.includes(word))) return false;
    }
  }
  return true;
}

/** The entries of `next` after those of `shown`, each once. */
export function appendPage(shown: readonly CatalogEntry[], next: readonly CatalogEntry[]) {
  const seen = new Set(shown.map((entry) => entry.id));
  return [...shown, ...next.filter((entry) => !seen.has(entry.id))];
}

/** Each count as a share of the largest, in percent; all 0 where every count is. */
export function barShares(counts: readonly number[]): number[] {
  const most = Math.max(0, ...counts);
  return counts.map((count) => (most === 0 ? 0 : Math.round((count / most) * 100)));
}

/** Where the entries of a recap are: the regions most are in, then the countries, five in all. */
export function recapPlaces(recap: CatalogRecap) {
  return [
    ...recap.topRegions.map((tally) => ({ kind: 'region' as const, ...tally })),
    ...recap.topCountries.map((tally) => ({ kind: 'country' as const, ...tally })),
  ].slice(0, 5);
}

/** The years a reader may narrow to: this one and the nine before it. */
export function recentYears(now: Date): number[] {
  const year = now.getFullYear();
  return Array.from({ length: 10 }, (_, index) => year - index);
}
