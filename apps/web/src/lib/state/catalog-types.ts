/**
 * The taste and place catalogs of a workspace (`/w/{workspaceId}/catalog`): collections
 * of restaurants, cafés, books, films and exhibitions, each entry with a half-star
 * rating, a one-line review, a day, tags, an optional place and an optional cover photo.
 * The API is fetched on demand (`Backend.catalogs`), with the catalog screen.
 */
import type { TripParsedLocation } from '../logic/trip-wire.ts';
import type { ColdStartWarning } from './reader-types.ts';

export type CatalogCategory = 'dining' | 'cafe_drink' | 'book' | 'film' | 'exhibition' | 'other';

export type CoverImageType = 'image/jpeg' | 'image/png' | 'image/webp' | 'image/gif' | 'image/avif';

export interface Catalog {
  id: string;
  workspaceId: string;
  title: string;
  icon: string;
  category: CatalogCategory;
  description: string;
  sortOrder: number;
  createdBy: string;
  createdAt: number;
  updatedAt: number;
  /** How many entries it has. */
  entryCount: number;
  /** How many of them are on the map. */
  placedCount: number;
}

/** What an import of saved places did. */
export interface CatalogPlacesImported {
  catalog: Catalog;
  catalogCreated: boolean;
  added: number;
  placed: number;
  existing: number;
  skipped: number;
  overLimit: number;
  warnings: ColdStartWarning[];
  warningsLeftOut: number;
}

export interface CatalogCover {
  contentType: CoverImageType;
  /** Changes with the photo: what its address carries so a new one is fetched. */
  version: string;
}

export interface CatalogEntry {
  id: string;
  workspaceId: string;
  catalogId: string;
  title: string;
  subtitle: string;
  /** Half stars, 1 to 10 (0.5 to 5 stars); null where not rated. */
  ratingHalf: number | null;
  oneLiner: string;
  notes: string;
  /** `YYYY-MM-DD`, or empty. */
  experiencedOn: string;
  tags: string[];
  lat: number | null;
  lng: number | null;
  placeName: string;
  formattedAddress: string;
  region: string;
  countryCode: string | null;
  mapsUrl: string;
  cover: CatalogCover | null;
  createdBy: string;
  createdAt: number;
  updatedAt: number;
}

export interface CatalogEntryPage {
  entries: CatalogEntry[];
  nextCursor: string | null;
}

export interface CatalogTally {
  name: string;
  count: number;
}

export interface CatalogRecap {
  year: number | null;
  totalCount: number;
  placedCount: number;
  ratedCount: number;
  photoCount: number;
  averageRatingHalf: number | null;
  /** How many entries have each rating: index 0 is half a star, index 9 five stars. */
  ratingHistogram: number[];
  /** How many fall in each month, January first. */
  monthlyCounts: number[];
  topEntries: CatalogEntry[];
  topCountries: CatalogTally[];
  topRegions: CatalogTally[];
  firstDay: string;
  lastDay: string;
}

export interface CreateCatalogRequest {
  title: string;
  category: CatalogCategory;
  icon?: string;
  description?: string;
}

export interface PatchCatalogRequest {
  title?: string | null;
  category?: CatalogCategory | null;
  icon?: string | null;
  description?: string | null;
  sortOrder?: number | null;
}

export interface CreateCatalogEntryRequest {
  title: string;
  subtitle?: string;
  ratingHalf?: number | null;
  oneLiner?: string;
  notes?: string;
  experiencedOn?: string;
  tags?: string[];
  lat?: number | null;
  lng?: number | null;
  locationText?: string;
  placeName?: string;
  formattedAddress?: string;
  region?: string;
  countryCode?: string;
  mapsUrl?: string;
}

export interface PatchCatalogEntryRequest {
  title?: string | null;
  subtitle?: string | null;
  ratingHalf?: number | null;
  oneLiner?: string | null;
  notes?: string | null;
  experiencedOn?: string | null;
  tags?: string[] | null;
  lat?: number | null;
  lng?: number | null;
  locationText?: string | null;
  placeName?: string | null;
  formattedAddress?: string | null;
  region?: string | null;
  countryCode?: string | null;
  mapsUrl?: string | null;
}

/** What a list of entries is narrowed to; an undefined filter narrows nothing. */
export interface CatalogEntryQuery {
  /** Only this catalog's entries; every catalog's when undefined. */
  catalogId?: string | undefined;
  /** The lowest rating in stars, 0.5 to 5 in halves. */
  minRating?: number | undefined;
  tag?: string | undefined;
  year?: number | undefined;
  hasLocation?: boolean | undefined;
  /** Words, each in the title, subtitle, review, place name or region. */
  q?: string | undefined;
  cursor?: string | undefined;
  limit?: number | undefined;
}

export interface CatalogsApi {
  listCatalogs(workspaceId: string, signal?: AbortSignal): Promise<Catalog[]>;
  createCatalog(workspaceId: string, request: CreateCatalogRequest): Promise<Catalog>;
  updateCatalog(
    workspaceId: string,
    catalogId: string,
    request: PatchCatalogRequest,
  ): Promise<Catalog>;
  deleteCatalog(workspaceId: string, catalogId: string): Promise<void>;
  listEntries(
    workspaceId: string,
    query: CatalogEntryQuery,
    signal?: AbortSignal,
  ): Promise<CatalogEntryPage>;
  createEntry(
    workspaceId: string,
    catalogId: string,
    request: CreateCatalogEntryRequest,
  ): Promise<CatalogEntry>;
  updateEntry(
    workspaceId: string,
    catalogId: string,
    entryId: string,
    request: PatchCatalogEntryRequest,
  ): Promise<CatalogEntry>;
  deleteEntry(workspaceId: string, catalogId: string, entryId: string): Promise<void>;
  /** Puts `photo` on the entry as its cover, replacing the one it had. */
  putCover(
    workspaceId: string,
    catalogId: string,
    entryId: string,
    photo: Blob,
  ): Promise<CatalogEntry>;
  removeCover(workspaceId: string, catalogId: string, entryId: string): Promise<CatalogEntry>;
  /** Where the entry's cover is read, from the page's own origin; none without one. */
  coverUrl(workspaceId: string, entry: CatalogEntry): string | undefined;
  recap(
    workspaceId: string,
    catalogId: string | undefined,
    year: number | undefined,
    signal?: AbortSignal,
  ): Promise<CatalogRecap>;
  /**
   * Records the saved places of a Google Takeout file (`Saved Places.json` or a saved
   * list's CSV) in `catalogId`, else in the catalog titled as the file, else a new one
   * of `category`. Read offline.
   */
  importPlaces(
    workspaceId: string,
    file: File,
    target: { catalogId?: string | undefined; category?: CatalogCategory | undefined },
  ): Promise<CatalogPlacesImported>;
  /** Reads coordinates and an optional label from a map link or coordinate text (offline). */
  parseLocation?: (
    workspaceId: string,
    text: string,
    signal?: AbortSignal,
  ) => Promise<TripParsedLocation>;
}

export interface CatalogsOfBackend {
  /** The taste and place catalogs, fetched as their own chunk on first use. */
  readonly catalogs?: () => Promise<CatalogsApi>;
}
