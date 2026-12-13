/**
 * Server HTTP implementation of the taste and place catalogs, under
 * `/api/v1/w/{workspaceId}/catalogs`. Loaded on demand (`ServerRequests.catalogs`), so
 * the pre-auth boot and the workspace shell carry none of it.
 */
import type { TripParsedLocation } from '../logic/trip-wire.ts';
import type {
  Catalog,
  CatalogEntry,
  CatalogEntryPage,
  CatalogCategory,
  CatalogEntryQuery,
  CatalogPlacesImported,
  CatalogRecap,
  CatalogsApi,
  CreateCatalogEntryRequest,
  CreateCatalogRequest,
  PatchCatalogEntryRequest,
  PatchCatalogRequest,
} from '../state/catalog-types.ts';

import type { Schemas } from './convert.ts';
import type { Http, RequestOptions } from './http.ts';
import { underWorkspace } from './requests.ts';
import { fileForm } from './upload-name.ts';

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type All<T extends readonly true[]> = T;
export type CatalogTypesAgree = All<
  [
    Same<Catalog, Schemas['Catalog']>,
    Same<CatalogEntry, Schemas['CatalogEntry']>,
    Same<CatalogEntryPage, Schemas['CatalogEntryPage']>,
    Same<CatalogRecap, Schemas['CatalogRecap']>,
    Same<CreateCatalogRequest, Schemas['CreateCatalog']>,
    Same<PatchCatalogRequest, Schemas['PatchCatalog']>,
    Same<CreateCatalogEntryRequest, Schemas['CreateCatalogEntry']>,
    Same<PatchCatalogEntryRequest, Schemas['PatchCatalogEntry']>,
    Same<CatalogPlacesImported, Schemas['CatalogPlacesImported']>,
    Same<TripParsedLocation, Schemas['TripParsedLocation']>,
  ]
>;

const ENTRY = '/catalogs/{catalogId}/entries/{entryId}';

/** The query of a list of entries, as the server reads it. */
function entryQuery(query: CatalogEntryQuery): Record<string, string | number | undefined> {
  return {
    catalogId: query.catalogId,
    minRating: query.minRating,
    tag: query.tag || undefined,
    year: query.year,
    hasLocation: query.hasLocation === undefined ? undefined : String(query.hasLocation),
    q: query.q?.trim() || undefined,
    cursor: query.cursor,
    limit: query.limit,
  };
}

export class ServerCatalogs implements CatalogsApi {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  #ask<T>(
    path: Parameters<typeof underWorkspace>[0],
    params: Record<string, string>,
    options: RequestOptions = {},
  ): Promise<T> {
    return this.#http.request<T>(underWorkspace(path), params, options);
  }

  listCatalogs(workspaceId: string, signal?: AbortSignal): Promise<Catalog[]> {
    return this.#ask<Schemas['Catalog'][]>('/catalogs', { workspaceId }, signal ? { signal } : {});
  }

  createCatalog(workspaceId: string, request: CreateCatalogRequest): Promise<Catalog> {
    const json: Schemas['CreateCatalog'] = request;
    return this.#ask('/catalogs', { workspaceId }, { method: 'POST', json });
  }

  updateCatalog(
    workspaceId: string,
    catalogId: string,
    request: PatchCatalogRequest,
  ): Promise<Catalog> {
    const json: Schemas['PatchCatalog'] = request;
    return this.#ask(
      '/catalogs/{catalogId}',
      { workspaceId, catalogId },
      { method: 'PATCH', json },
    );
  }

  async deleteCatalog(workspaceId: string, catalogId: string): Promise<void> {
    await this.#ask('/catalogs/{catalogId}', { workspaceId, catalogId }, { method: 'DELETE' });
  }

  listEntries(
    workspaceId: string,
    query: CatalogEntryQuery,
    signal?: AbortSignal,
  ): Promise<CatalogEntryPage> {
    const asked = entryQuery(query);
    return this.#ask<Schemas['CatalogEntryPage']>(
      '/catalog-entries',
      { workspaceId },
      signal ? { query: asked, signal } : { query: asked },
    );
  }

  createEntry(
    workspaceId: string,
    catalogId: string,
    request: CreateCatalogEntryRequest,
  ): Promise<CatalogEntry> {
    const json: Schemas['CreateCatalogEntry'] = request;
    return this.#ask(
      '/catalogs/{catalogId}/entries',
      { workspaceId, catalogId },
      { method: 'POST', json },
    );
  }

  updateEntry(
    workspaceId: string,
    catalogId: string,
    entryId: string,
    request: PatchCatalogEntryRequest,
  ): Promise<CatalogEntry> {
    const json: Schemas['PatchCatalogEntry'] = request;
    return this.#ask(ENTRY, { workspaceId, catalogId, entryId }, { method: 'PATCH', json });
  }

  async deleteEntry(workspaceId: string, catalogId: string, entryId: string): Promise<void> {
    await this.#ask(ENTRY, { workspaceId, catalogId, entryId }, { method: 'DELETE' });
  }

  putCover(
    workspaceId: string,
    catalogId: string,
    entryId: string,
    photo: Blob,
  ): Promise<CatalogEntry> {
    return this.#ask(
      `${ENTRY}/cover`,
      { workspaceId, catalogId, entryId },
      { method: 'PUT', bytes: photo, headers: { 'Content-Type': photo.type || 'image/jpeg' } },
    );
  }

  removeCover(workspaceId: string, catalogId: string, entryId: string): Promise<CatalogEntry> {
    return this.#ask(`${ENTRY}/cover`, { workspaceId, catalogId, entryId }, { method: 'DELETE' });
  }

  coverUrl(workspaceId: string, entry: CatalogEntry): string | undefined {
    if (!entry.cover) return undefined;
    return this.#http.url(
      underWorkspace(`${ENTRY}/cover`),
      { workspaceId, catalogId: entry.catalogId, entryId: entry.id },
      { v: entry.cover.version },
    );
  }

  recap(
    workspaceId: string,
    catalogId: string | undefined,
    year: number | undefined,
    signal?: AbortSignal,
  ): Promise<CatalogRecap> {
    const query = { catalogId, year };
    return this.#ask<Schemas['CatalogRecap']>(
      '/catalog-recap',
      { workspaceId },
      signal ? { query, signal } : { query },
    );
  }

  importPlaces(
    workspaceId: string,
    file: File,
    target: { catalogId?: string | undefined; category?: CatalogCategory | undefined },
  ): Promise<CatalogPlacesImported> {
    const form = fileForm(file);
    if (target.catalogId) form.set('catalogId', target.catalogId);
    if (target.category) form.set('category', target.category);
    return this.#ask<Schemas['CatalogPlacesImported']>(
      '/catalogs/import-places',
      { workspaceId },
      { method: 'POST', form },
    );
  }

  parseLocation(
    workspaceId: string,
    text: string,
    signal?: AbortSignal,
  ): Promise<TripParsedLocation> {
    const json: Schemas['ParseCatalogLocation'] = { text };
    return this.#ask<Schemas['TripParsedLocation']>(
      '/catalog-location/parse',
      { workspaceId },
      { method: 'POST', json, ...(signal ? { signal } : {}) },
    );
  }
}
