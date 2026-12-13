/**
 * Wave 25B Paper RAG library, page-level search, visibility, DOI/arXiv ingest,
 * bibliography import, card/wiki citations, and Lab Citation Backlinks types at
 * the data boundary (`Backend.library`). Loaded lazily on first use so pre-auth,
 * shell, board, wiki, and file-viewer chunks carry zero bytes of library code.
 */
import type { DownloadedFile } from './backend-model.ts';

export type PaperScope = 'all' | 'mine' | 'shared';
export type PaperVisibilityKind = 'owner' | 'workspace';
export type IngestStatus = 'none' | 'pending' | 'running' | 'done' | 'skipped' | 'dead_letter';
export type SkipReason =
  | 'encrypted'
  | 'scanned_no_text'
  | 'over_size'
  | 'unsupported_format'
  | 'os_junk'
  | 'empty_file'
  | 'not_a_pdf'
  | 'plan_limit';
/** What the pieces of a file read for the library are, told by its bytes. */
export type PieceKind = 'page' | 'passage';
export type CitationTargetKind = 'card' | 'wiki_page';
export type BibliographyFormat = 'bibtex' | 'ris';
export type AnnotationType = 'highlight' | 'note' | 'image' | 'ink' | 'underline';

export interface AnnotationPosition {
  pageIndex: number;
  paths?: number[][][] | null;
  rects?: number[][];
  rotation?: number | null;
}

export interface LibraryAnnotation {
  annotationKey: string;
  annotationType: AnnotationType;
  attachmentKey?: string | null;
  color?: string | null;
  comment?: string | null;
  createdAt: number;
  itemKey: string;
  itemVersion: number;
  libraryId: string;
  ownerId: string;
  pageLabel?: string | null;
  position: AnnotationPosition;
  sortIndex?: string | null;
  text?: string | null;
  updatedAt: number;
}

export interface LibraryAnnotationsPage {
  annotations: LibraryAnnotation[];
  nextCursor: string | null;
}

export interface ListLibraryAnnotationsQuery {
  libraryId?: string | undefined;
  itemKey?: string | undefined;
  limit?: number | undefined;
  after?: string | undefined;
}

export interface LibraryAuthor {
  family?: string | null;
  given?: string | null;
  literal?: string | null;
}

export interface LibraryItemView {
  ownerId: string;
  libraryId: string;
  itemKey: string;
  visibility: PaperVisibilityKind;
  workspaceId?: string | null;
  isOwner: boolean;
  canOpenFile: boolean;
  title?: string | null;
  authors?: LibraryAuthor[] | null;
  year?: number | null;
  doi?: string | null;
  venue?: string | null;
  citekey?: string | null;
  davNodeId?: string | null;
  fileName?: string | null;
  pageCount: number;
  pieceKind?: PieceKind | null;
  ingestStatus: IngestStatus;
  skipReason?: SkipReason | null;
  backlinkCount: number;
  createdAt: number;
  updatedAt: number;
}

export interface LibraryItemListResponse {
  items: LibraryItemView[];
  total: number;
}

export interface PaperBacklinkView {
  citationId: string;
  workspaceId: string;
  containerId: string;
  containerTitle: string;
  blockId: string;
  blockTitle: string;
  targetKind: CitationTargetKind;
  pageNumber?: number | null;
  quote?: string | null;
  createdAt: number;
  /** The card or page cites the item in its text (`[@key]`), not by a citation attached to it. */
  inline: boolean;
}

/** What a citation key names for the reader (`resolveCitekeys`): an item, or none. */
export interface CitekeyResolution {
  key: string;
  item: LibraryItemView | null;
  /** The reader's own private item of the key, where a shared paper has it and is named. */
  shadowedOwn?: LibraryItemView | null;
}

export interface CitekeyResolutionResponse {
  citations: CitekeyResolution[];
}

/** What a library export writes: the reader's items of a scope, or one item. */
export interface LibraryExportQuery {
  format: BibliographyFormat;
  scope?: PaperScope | undefined;
  itemKey?: string | undefined;
  ownerId?: string | undefined;
  libraryId?: string | undefined;
}

/** One paper, by its library item (`ownerId`, `libraryId`, `itemKey`) or by its file. */
export interface PaperRef {
  ownerId?: string | undefined;
  libraryId?: string | undefined;
  itemKey?: string | undefined;
  davNodeId?: string | undefined;
}

export interface LibraryItemDetailView {
  item: LibraryItemView;
  backlinks: PaperBacklinkView[];
}

export interface SnippetHighlight {
  start: number;
  end: number;
}

export interface PaperSearchHit {
  ownerId?: string | null;
  libraryId?: string | null;
  itemKey?: string | null;
  davNodeId?: string | null;
  visibility: PaperVisibilityKind;
  title: string;
  authors?: LibraryAuthor[] | null;
  year?: number | null;
  doi?: string | null;
  venue?: string | null;
  citekey?: string | null;
  pageNumber?: number | null;
  pieceKind?: PieceKind | null;
  snippet: string;
  highlights: SnippetHighlight[];
  score: number;
  canOpenFile: boolean;
}

/** What became of a search's vectors: `on`, or why it went by its words alone. */
export type VectorsUsed =
  | 'on'
  | 'vectors_off'
  | 'indexing'
  | 'busy'
  | 'breaker_open'
  | 'timeout'
  | 'rate_limited'
  | 'provider_failed';

export interface PaperSearchResponse {
  hits: PaperSearchHit[];
  queryCut: boolean;
  vectors?: VectorsUsed | null;
}

/**
 * The papers likest one (`GET /library/similar`), by the vectors already made of their
 * pages: none where `vectors` is not `on`.
 */
export interface SimilarPapers {
  hits: PaperSearchHit[];
  vectors: VectorsUsed;
}

export interface PaperPageView {
  pageNumber: number;
  text: string;
}

export interface PaperPagesResponse {
  davNodeId: string;
  item?: LibraryItemView | null;
  pages: PaperPageView[];
  totalPages: number;
  truncated: boolean;
  backlinks?: PaperBacklinkView[];
}

export interface VisibilityItemRef {
  libraryId?: string | null;
  itemKey: string;
}

export interface BatchVisibilityRequest {
  items: VisibilityItemRef[];
  visibility: PaperVisibilityKind;
}

/** An item shared under a new citation key: its key was another shared item's there. */
export interface RekeyedItem {
  libraryId: string;
  itemKey: string;
  from: string;
  to: string;
}

export interface BatchVisibilityResponse {
  updated: number;
  rekeyed: RekeyedItem[];
}

export interface IngestIdentifierRequest {
  identifier: string;
  visibility?: PaperVisibilityKind;
}

export interface IngestIdentifierResponse {
  item: LibraryItemView;
  pdfQueued: boolean;
}

export interface ImportBibliographyResponse {
  imported: number;
  updated: number;
  skipped: number;
  items: LibraryItemView[];
}

export interface CreateCitationRequest {
  ownerId?: string | null;
  libraryId?: string | null;
  itemKey?: string | null;
  davNodeId?: string | null;
  page?: number | null;
  quote?: string | null;
}

export interface PaperCitationView {
  id: string;
  cardId: string | null;
  containerId: string;
  blockId: string;
  targetKind: CitationTargetKind;
  ownerId: string | null;
  libraryId: string | null;
  itemKey: string | null;
  davNodeId: string | null;
  title: string | null;
  authors: LibraryAuthor[] | null;
  year: number | null;
  doi: string | null;
  venue: string | null;
  citekey: string | null;
  page: number | null;
  quote: string | null;
  canOpenFile: boolean;
  createdAt: number;
}

export interface PaperBacklinksResponse {
  backlinks: PaperBacklinkView[];
}

export interface ListLibraryItemsQuery {
  scope?: PaperScope | undefined;
  limit?: number | undefined;
  offset?: number | undefined;
}

export interface SearchLibraryPapersQuery {
  q: string;
  scope?: PaperScope | undefined;
  limit?: number | undefined;
}

export interface ReadLibraryPagesQuery {
  davNodeId?: string | undefined;
  ownerId?: string | undefined;
  libraryId?: string | undefined;
  itemKey?: string | undefined;
  fromPage?: number | undefined;
  toPage?: number | undefined;
}

export interface LibraryApi {
  listItems(
    workspaceId: string,
    query?: ListLibraryItemsQuery,
    signal?: AbortSignal,
  ): Promise<LibraryItemListResponse>;
  getItemDetail(
    workspaceId: string,
    itemKey: string,
    options?: { ownerId?: string | undefined; libraryId?: string | undefined },
    signal?: AbortSignal,
  ): Promise<LibraryItemDetailView>;
  batchUpdateVisibility(
    workspaceId: string,
    request: BatchVisibilityRequest,
  ): Promise<BatchVisibilityResponse>;
  searchPapers(
    workspaceId: string,
    query: SearchLibraryPapersQuery,
    signal?: AbortSignal,
  ): Promise<PaperSearchResponse>;
  readPages(
    workspaceId: string,
    query: ReadLibraryPagesQuery,
    signal?: AbortSignal,
  ): Promise<PaperPagesResponse>;
  downloadFile(
    workspaceId: string,
    davNodeId: string,
    signal?: AbortSignal,
  ): Promise<DownloadedFile>;
  ingestIdentifier(
    workspaceId: string,
    request: IngestIdentifierRequest,
  ): Promise<IngestIdentifierResponse>;
  importBibliography(
    workspaceId: string,
    content: string,
    format?: BibliographyFormat,
  ): Promise<ImportBibliographyResponse>;
  listBacklinks(
    workspaceId: string,
    query: PaperRef,
    signal?: AbortSignal,
  ): Promise<PaperBacklinksResponse>;
  similarPapers(workspaceId: string, query: PaperRef, signal?: AbortSignal): Promise<SimilarPapers>;
  listCardCitations(
    workspaceId: string,
    cardId: string,
    signal?: AbortSignal,
  ): Promise<PaperCitationView[]>;
  createCardCitation(
    workspaceId: string,
    cardId: string,
    request: CreateCitationRequest,
  ): Promise<PaperCitationView>;
  deleteCardCitation(workspaceId: string, cardId: string, citationId: string): Promise<void>;
  listBlockCitations?(
    workspaceId: string,
    containerId: string,
    blockId: string,
    signal?: AbortSignal,
  ): Promise<PaperCitationView[]>;
  createBlockCitation?(
    workspaceId: string,
    containerId: string,
    blockId: string,
    request: CreateCitationRequest,
  ): Promise<PaperCitationView>;
  deleteBlockCitation?(
    workspaceId: string,
    containerId: string,
    blockId: string,
    citationId: string,
  ): Promise<void>;
  listAnnotations?(
    workspaceId: string,
    query?: ListLibraryAnnotationsQuery,
    signal?: AbortSignal,
  ): Promise<LibraryAnnotationsPage>;
  /** What `keys` (at most 50) name for the reader, each once, in the order asked. */
  resolveCitekeys(
    workspaceId: string,
    keys: readonly string[],
    signal?: AbortSignal,
  ): Promise<CitekeyResolutionResponse>;
  /** The reader's items of a scope, or one item, as `.bib` or `.ris`. */
  exportBibliography(workspaceId: string, query: LibraryExportQuery): Promise<DownloadedFile>;
  /** What a card or a wiki page cites, as `.bib` or `.ris`. */
  exportCited(
    workspaceId: string,
    containerId: string,
    blockId: string,
    format: BibliographyFormat,
  ): Promise<DownloadedFile>;
  /** A card or a wiki page for Overleaf: a ZIP of its Markdown, `main.tex` and `references.bib`. */
  exportOverleaf(
    workspaceId: string,
    containerId: string,
    blockId: string,
  ): Promise<DownloadedFile>;
}

export interface LibraryOfBackend {
  /** Paper RAG library & citations API, dynamically imported on first use. */
  readonly library?: () => Promise<LibraryApi>;
}
