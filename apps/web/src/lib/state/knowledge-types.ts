/**
 * What a wiki's pages say of themselves and of each other, as a vault of
 * notes does: a page's front matter (`getPageProperties`), the page a link by
 * title waits for (`createPageFromStub`), what says a note's name without
 * linking it (`getUnlinkedMentions`), the pages found by their tags and
 * properties (`queryNotes`), and a board's canvas view as JSON Canvas
 * (`exportCanvas`, `importCanvas`). A vault itself goes out as a ZIP
 * (`exportObsidianVault`) and comes in as an import of the format `obsidian`.
 * None through a public link; nothing of a diary is ever in any of it.
 */
import type { DownloadedFile, DownloadOptions } from './backend.ts';
import type { LinkedBlock } from './references.ts';

/** The kinds of value a property of a page has. */
export type PropertyKind = 'text' | 'number' | 'date' | 'checkbox' | 'select' | 'url';

/** Every kind, in the order a menu offers them. */
export const PROPERTY_KINDS: readonly PropertyKind[] = [
  'text',
  'number',
  'date',
  'checkbox',
  'select',
  'url',
];

export interface PageProperty {
  readonly key: string;
  readonly type: PropertyKind;
  /** A text, a number or yes or no, as its kind is; a day is `YYYY-MM-DD`. */
  readonly value: string | number | boolean;
}

/** A page's front matter: the other names it is found by, its tags and its properties. */
export interface PageFrontmatter {
  readonly aliases: readonly string[];
  readonly tags: readonly string[];
  readonly properties: readonly PageProperty[];
}

/** The most other names, tags and properties a page has (the server's). */
export const ALIASES_MAX = 20;
export const TAGS_MAX = 30;
export const PROPERTIES_MAX = 40;

/** How a property of the pages found is compared. */
export type FilterOp = 'eq' | 'neq' | 'contains' | 'gte' | 'lte' | 'exists';

export interface PropertyFilter {
  readonly key: string;
  readonly op: FilterOp;
  /** None for `exists`. */
  readonly value?: string | number | boolean;
}

/** What the pages found are in the order of: a time, the title, or `property:<name>`. */
export type NoteSort = 'updated_at' | 'created_at' | 'title' | `property:${string}`;

/** A question of the notes: the pages of the reader's wikis it finds, in its order. */
export interface NoteQuery {
  /** Pages with a tag that is this or under it (`work` finds `work/q3`); empty for any. */
  readonly tagPrefix?: string;
  /** The wikis looked in; every wiki the reader reads for none. */
  readonly containerIds?: readonly string[];
  /** At most eight. */
  readonly propertyFilters?: readonly PropertyFilter[];
  readonly sortBy?: NoteSort;
  readonly sortDir?: 'asc' | 'desc';
  /** At most 200; 50 unless given. */
  readonly limit?: number;
}

export const NOTE_QUERY_FILTERS_MAX = 8;
export const NOTE_QUERY_LIMIT_MAX = 200;

export interface NoteRow {
  readonly id: string;
  readonly title: string;
  readonly icon: string;
  readonly containerId: string;
  readonly containerTitle: string;
  readonly createdAt: number;
  readonly updatedAt: number;
  readonly aliases: readonly string[];
  readonly tags: readonly string[];
  readonly properties: readonly PageProperty[];
}

export interface NotesFound {
  readonly notes: readonly NoteRow[];
  /** Whether more pages were found than the limit let in. */
  readonly truncated: boolean;
}

/** The page a link by title waited for, and what of the wiki now links to it. */
export interface StubPageMade {
  readonly pageId: string;
  readonly title: string;
  /** False where a page of the title was there already, which is the one given. */
  readonly created: boolean;
  /** How many pages had waited for it, and how many of them now link to it. */
  readonly resolvedStubs: number;
  readonly linkedSources: number;
}

/** A text that says a note's name, or another name of it, without linking it. */
export interface UnlinkedMention {
  readonly sourceId: string;
  readonly sourceKind: 'card' | 'page' | 'unit';
  readonly sourceTitle: string;
  readonly containerId: string;
  readonly containerTitle: string;
  /** The words around the first mention. */
  readonly snippet: string;
  /** The name it says, as the note is called. */
  readonly matchedTerm: string;
}

/** The most mentions a note is told of (the server's). */
export const UNLINKED_MENTIONS_MAX = 50;

/** What an import of a canvas made. */
export interface CanvasImported {
  readonly createdCardIds: readonly string[];
  readonly skippedNodes: number;
  readonly relations: number;
  readonly skippedEdges: number;
  /** Whether the cards stand where their nodes stood, on the canvas view. */
  readonly placed: boolean;
}

/** The greatest canvas an import takes, in bytes (the server's). */
export const CANVAS_IMPORT_MAX_BYTES = 5 * 1024 * 1024;

export interface Knowledge {
  /** The front matter of the page; 404 for a page the reader does not read. */
  properties(wikiId: string, pageId: string): Promise<PageFrontmatter>;
  /** Makes it the page's front matter, whole, and gives it as it was kept. For the wiki's editors. */
  putProperties(wikiId: string, pageId: string, written: PageFrontmatter): Promise<PageFrontmatter>;
  /** The page of the title, made where the wiki has none; the pages that waited for it link to it. */
  pageFromStub(wikiId: string, title: string): Promise<StubPageMade>;
  /** What says the name of the card, page or unit without linking it, at most fifty. */
  unlinkedMentions(workspaceId: string, blockId: string): Promise<UnlinkedMention[]>;
  /** Makes the first such mention in `sourceId` a reference to the block, and tells what it is. */
  linkMention(
    workspaceId: string,
    blockId: string,
    sourceId: string,
    term: string,
  ): Promise<LinkedBlock>;
  /** The pages of the workspace the question finds. */
  queryNotes(workspaceId: string, query: NoteQuery, signal?: AbortSignal): Promise<NotesFound>;
  /** The canvas view as JSON Canvas (`.canvas`). */
  exportCanvas(boardId: string, viewId: string): Promise<DownloadedFile>;
  /** Makes a card of each text of the canvas, placed on the canvas view `viewId` where one is named. */
  importCanvas(boardId: string, viewId: string | undefined, canvas: Blob): Promise<CanvasImported>;
  /** The wiki as an Obsidian vault (`.zip`); none where the backend writes no ZIP. */
  readonly exportVault:
    ((wikiId: string, options?: DownloadOptions) => Promise<DownloadedFile>) | undefined;
}

/** Where a backend keeps what pages say of each other; none through a public link. */
export interface KnowledgeOfBackend {
  readonly knowledge: Knowledge | undefined;
}
