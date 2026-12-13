/**
 * Server HTTP implementation of `/api/v1/w/{workspaceId}/library/*` and
 * `/api/v1/w/{workspaceId}/cards/{cardId}/citations`. Loaded lazily on demand
 * (`ServerRequests.library`) so pre-auth, shell, board, wiki, and file-viewer
 * chunks carry zero bytes of library client code.
 */
import type { DownloadedFile } from '../state/backend-model.ts';
import type {
  BatchVisibilityRequest,
  BatchVisibilityResponse,
  BibliographyFormat,
  CitekeyResolution,
  CitekeyResolutionResponse,
  CreateCitationRequest,
  ImportBibliographyResponse,
  IngestIdentifierRequest,
  IngestIdentifierResponse,
  LibraryAnnotation,
  LibraryAnnotationsPage,
  LibraryApi,
  LibraryAuthor,
  LibraryExportQuery,
  LibraryItemDetailView,
  LibraryItemListResponse,
  LibraryItemView,
  ListLibraryAnnotationsQuery,
  ListLibraryItemsQuery,
  PaperBacklinksResponse,
  PaperBacklinkView,
  PaperCitationView,
  PaperPagesResponse,
  PaperPageView,
  PaperRef,
  PaperSearchHit,
  PaperSearchResponse,
  ReadLibraryPagesQuery,
  SearchLibraryPapersQuery,
  SimilarPapers,
  SnippetHighlight,
} from '../state/library-types.ts';

import type { Schemas } from './convert.ts';
import { dispositionName } from './download.ts';
import type { Http, RequestOptions } from './http.ts';
import { underWorkspace } from './requests.ts';

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type All<T extends readonly true[]> = T;
export type LibraryTypesAgree = All<
  [
    Same<LibraryAuthor, Schemas['LibraryAuthor']>,
    Same<LibraryItemView, Schemas['LibraryItemView']>,
    Same<LibraryItemListResponse, Schemas['LibraryItemListResponse']>,
    Same<LibraryItemDetailView, Schemas['LibraryItemDetailView']>,
    Same<SnippetHighlight, Schemas['SnippetHighlight']>,
    Same<PaperSearchHit, Schemas['PaperSearchHit']>,
    Same<PaperSearchResponse, Schemas['PaperSearchResponse']>,
    Same<PaperPageView, Schemas['PaperPageView']>,
    Same<PaperPagesResponse, Schemas['PaperPagesResponse']>,
    Same<BatchVisibilityRequest, Schemas['BatchVisibilityRequest']>,
    Same<BatchVisibilityResponse, Schemas['BatchVisibilityResponse']>,
    Same<IngestIdentifierRequest, Schemas['IngestIdentifierRequest']>,
    Same<IngestIdentifierResponse, Schemas['IngestIdentifierResponse']>,
    Same<ImportBibliographyResponse, Schemas['ImportBibliographyResponse']>,
    Same<CreateCitationRequest, Schemas['CreateCitationRequest']>,
    Same<PaperCitationView, Schemas['PaperCitationView']>,
    Same<PaperBacklinkView, Schemas['PaperBacklinkView']>,
    Same<PaperBacklinksResponse, Schemas['PaperBacklinksResponse']>,
    Same<CitekeyResolution, Schemas['CitekeyResolution']>,
    Same<CitekeyResolutionResponse, Schemas['CitekeyResolutionResponse']>,
    Same<SimilarPapers, Schemas['SimilarPapers']>,
    Same<LibraryAnnotation, Schemas['LibraryAnnotation']>,
    Same<LibraryAnnotationsPage, Schemas['LibraryAnnotationsPage']>,
  ]
>;

export class ServerLibrary implements LibraryApi {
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

  listItems(
    workspaceId: string,
    query: ListLibraryItemsQuery = {},
    signal?: AbortSignal,
  ): Promise<LibraryItemListResponse> {
    return this.#ask<Schemas['LibraryItemListResponse']>(
      '/library/items',
      { workspaceId },
      {
        query: { scope: query.scope, limit: query.limit, offset: query.offset },
        ...(signal ? { signal } : {}),
      },
    );
  }

  getItemDetail(
    workspaceId: string,
    itemKey: string,
    options: { ownerId?: string | undefined; libraryId?: string | undefined } = {},
    signal?: AbortSignal,
  ): Promise<LibraryItemDetailView> {
    return this.#ask<Schemas['LibraryItemDetailView']>(
      '/library/items/{itemKey}',
      { workspaceId, itemKey },
      {
        query: { ownerId: options.ownerId, libraryId: options.libraryId },
        ...(signal ? { signal } : {}),
      },
    );
  }

  batchUpdateVisibility(
    workspaceId: string,
    request: BatchVisibilityRequest,
  ): Promise<BatchVisibilityResponse> {
    const json: Schemas['BatchVisibilityRequest'] = request;
    return this.#ask<Schemas['BatchVisibilityResponse']>(
      '/library/visibility',
      { workspaceId },
      { method: 'POST', json },
    );
  }

  searchPapers(
    workspaceId: string,
    query: SearchLibraryPapersQuery,
    signal?: AbortSignal,
  ): Promise<PaperSearchResponse> {
    return this.#ask<Schemas['PaperSearchResponse']>(
      '/library/search',
      { workspaceId },
      {
        query: { q: query.q, scope: query.scope, limit: query.limit },
        ...(signal ? { signal } : {}),
      },
    );
  }

  readPages(
    workspaceId: string,
    query: ReadLibraryPagesQuery,
    signal?: AbortSignal,
  ): Promise<PaperPagesResponse> {
    return this.#ask<Schemas['PaperPagesResponse']>(
      '/library/pages',
      { workspaceId },
      {
        query: {
          davNodeId: query.davNodeId,
          ownerId: query.ownerId,
          libraryId: query.libraryId,
          itemKey: query.itemKey,
          fromPage: query.fromPage,
          toPage: query.toPage,
        },
        ...(signal ? { signal } : {}),
      },
    );
  }

  async downloadFile(
    workspaceId: string,
    davNodeId: string,
    signal?: AbortSignal,
  ): Promise<DownloadedFile> {
    const response = await this.#http.respond(
      underWorkspace('/library/files/{davNodeId}'),
      { workspaceId, davNodeId },
      signal ? { signal } : {},
    );
    const name = (
      dispositionName(response.headers.get('Content-Disposition')) ?? 'paper.pdf'
    ).normalize('NFC');
    return { bytes: await response.blob(), name };
  }

  ingestIdentifier(
    workspaceId: string,
    request: IngestIdentifierRequest,
  ): Promise<IngestIdentifierResponse> {
    const json: Schemas['IngestIdentifierRequest'] = request;
    return this.#ask<Schemas['IngestIdentifierResponse']>(
      '/library/ingest/identifier',
      { workspaceId },
      { method: 'POST', json },
    );
  }

  importBibliography(
    workspaceId: string,
    content: string,
    format?: BibliographyFormat,
  ): Promise<ImportBibliographyResponse> {
    const bytes = new Blob([content], { type: 'text/plain; charset=utf-8' });
    return this.#ask<Schemas['ImportBibliographyResponse']>(
      '/library/import/bibliography',
      { workspaceId },
      {
        method: 'POST',
        bytes,
        headers: { 'Content-Type': 'text/plain; charset=utf-8' },
        ...(format ? { query: { format } } : {}),
      },
    );
  }

  listBacklinks(
    workspaceId: string,
    query: PaperRef,
    signal?: AbortSignal,
  ): Promise<PaperBacklinksResponse> {
    return this.#ask<Schemas['PaperBacklinksResponse']>(
      '/library/backlinks',
      { workspaceId },
      {
        query: { ...query },
        ...(signal ? { signal } : {}),
      },
    );
  }

  similarPapers(
    workspaceId: string,
    query: PaperRef,
    signal?: AbortSignal,
  ): Promise<SimilarPapers> {
    return this.#ask<Schemas['SimilarPapers']>(
      '/library/similar',
      { workspaceId },
      {
        query: { ...query },
        ...(signal ? { signal } : {}),
      },
    );
  }

  listCardCitations(
    workspaceId: string,
    cardId: string,
    signal?: AbortSignal,
  ): Promise<PaperCitationView[]> {
    return this.#ask<Schemas['PaperCitationView'][]>(
      '/cards/{cardId}/citations',
      { workspaceId, cardId },
      signal ? { signal } : {},
    );
  }

  createCardCitation(
    workspaceId: string,
    cardId: string,
    request: CreateCitationRequest,
  ): Promise<PaperCitationView> {
    const json: Schemas['CreateCitationRequest'] = request;
    return this.#ask<Schemas['PaperCitationView']>(
      '/cards/{cardId}/citations',
      { workspaceId, cardId },
      { method: 'POST', json },
    );
  }

  async deleteCardCitation(workspaceId: string, cardId: string, citationId: string): Promise<void> {
    await this.#ask(
      '/cards/{cardId}/citations/{citationId}',
      { workspaceId, cardId, citationId },
      { method: 'DELETE' },
    );
  }

  listBlockCitations(
    workspaceId: string,
    containerId: string,
    blockId: string,
    signal?: AbortSignal,
  ): Promise<PaperCitationView[]> {
    return this.#ask<Schemas['PaperCitationView'][]>(
      '/containers/{containerId}/blocks/{blockId}/citations',
      { workspaceId, containerId, blockId },
      signal ? { signal } : {},
    );
  }

  createBlockCitation(
    workspaceId: string,
    containerId: string,
    blockId: string,
    request: CreateCitationRequest,
  ): Promise<PaperCitationView> {
    const json: Schemas['CreateCitationRequest'] = request;
    return this.#ask<Schemas['PaperCitationView']>(
      '/containers/{containerId}/blocks/{blockId}/citations',
      { workspaceId, containerId, blockId },
      { method: 'POST', json },
    );
  }

  async deleteBlockCitation(
    workspaceId: string,
    containerId: string,
    blockId: string,
    citationId: string,
  ): Promise<void> {
    await this.#ask(
      '/containers/{containerId}/blocks/{blockId}/citations/{citationId}',
      { workspaceId, containerId, blockId, citationId },
      { method: 'DELETE' },
    );
  }

  listAnnotations(
    workspaceId: string,
    query: ListLibraryAnnotationsQuery = {},
    signal?: AbortSignal,
  ): Promise<LibraryAnnotationsPage> {
    return this.#ask<Schemas['LibraryAnnotationsPage']>(
      '/library/annotations',
      { workspaceId },
      {
        query: {
          libraryId: query.libraryId,
          itemKey: query.itemKey,
          limit: query.limit,
          after: query.after,
        },
        ...(signal ? { signal } : {}),
      },
    );
  }

  resolveCitekeys(
    workspaceId: string,
    keys: readonly string[],
    signal?: AbortSignal,
  ): Promise<CitekeyResolutionResponse> {
    return this.#ask<Schemas['CitekeyResolutionResponse']>(
      '/library/citekeys',
      { workspaceId },
      { query: { keys: keys.join(',') }, ...(signal ? { signal } : {}) },
    );
  }

  /** The file an export answers with, under the name its `Content-Disposition` gives. */
  async #download(response: Response, fallback: string): Promise<DownloadedFile> {
    const name = (
      dispositionName(response.headers.get('Content-Disposition')) ?? fallback
    ).normalize('NFC');
    return { bytes: await response.blob(), name };
  }

  async exportBibliography(
    workspaceId: string,
    query: LibraryExportQuery,
  ): Promise<DownloadedFile> {
    const response = await this.#http.respond(
      underWorkspace('/library/export'),
      { workspaceId },
      {
        query: {
          format: query.format,
          scope: query.scope,
          itemKey: query.itemKey,
          ownerId: query.ownerId,
          libraryId: query.libraryId,
        },
      },
    );
    return this.#download(response, `library.${query.format === 'ris' ? 'ris' : 'bib'}`);
  }

  async exportCited(
    workspaceId: string,
    containerId: string,
    blockId: string,
    format: BibliographyFormat,
  ): Promise<DownloadedFile> {
    const response = await this.#http.respond(
      underWorkspace('/containers/{containerId}/blocks/{blockId}/bibliography'),
      { workspaceId, containerId, blockId },
      { query: { format } },
    );
    return this.#download(response, `references.${format === 'ris' ? 'ris' : 'bib'}`);
  }

  async exportOverleaf(
    workspaceId: string,
    containerId: string,
    blockId: string,
  ): Promise<DownloadedFile> {
    const response = await this.#http.respond(
      underWorkspace('/containers/{containerId}/blocks/{blockId}/overleaf'),
      { workspaceId, containerId, blockId },
    );
    return this.#download(response, 'page.zip');
  }
}
