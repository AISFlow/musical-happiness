/**
 * Finding cards, pages and papers by what they say, part of the data boundary
 * (`backend.ts`): the server's `searchWorkspaceContent`, which its database
 * answers (`searchEnabled` of the client configuration says so). A search that
 * is not answered in time is 503 `search_unavailable`.
 */

import type { ContainerKind } from '../logic/wire.ts';

import type { TripDayOf } from './trip-note-name.ts';

/** What a search finds in a container: a card of a board, a page of a wiki, an entry of a diary or of a journal, a unit of a course, or a trip. */
export type SearchKind = 'card' | 'page' | 'entry' | 'journal_entry' | 'unit' | 'trip';

/**
 * Where a search looks: everywhere; the cards of the boards; the pages of the
 * wikis; the papers of the library; or only the files the cards and pages
 * show, by their names and their text.
 */
export type SearchScope = 'all' | 'boards' | 'wikis' | 'papers' | 'files';

/** A stretch of a snippet: plain text, which matched what was asked or not. */
export interface SnippetPart {
  text: string;
  matched: boolean;
}

/** One card, page, entry, unit or trip a search found, which the reader reads now. */
export interface BlockHit {
  id: string;
  kind: SearchKind;
  /** The board the card is on, the wiki the page is in, or the diary the entry is in. */
  containerId: string;
  containerKind: ContainerKind;
  /** The title of the board, wiki, diary or course; empty if untitled. */
  containerTitle?: string;
  /** Its title as it is now. */
  title: string;
  /** A card's number on its board; none for a page. */
  number?: number;
  /** Project unique card key (`LAB-42`) when the card's board configures `cardIdPrefix`. */
  cardKey?: string;
  /** The name of the file it shows whose name or text matched; none where its own text did. */
  file?: string;
  /** The day of its trip a note of a trip's days is, which names it when it has no title. */
  tripDay?: TripDayOf;
  /**
   * A piece of its body around what matched, its stretches one after the
   * other; empty for a body that changed a moment ago, or has nothing to show.
   */
  snippet: SnippetPart[];
}

/** How the library opens a paper: by its item where it is one, else by its file. */
export interface PaperPlace {
  ownerId?: string;
  libraryId?: string;
  itemKey?: string;
  davNodeId?: string;
}

/** A paper of the library a search found, at the page that matched best. */
export interface PaperHit {
  /** The paper: its file, or its item where it has none. */
  id: string;
  kind: 'paper';
  title: string;
  /** The page the match is on; none where its title or authors matched. */
  page?: number;
  paper: PaperPlace;
  snippet: SnippetPart[];
  /** A paper is in no container, and shows no file. */
  containerId?: undefined;
  containerKind?: undefined;
  containerTitle?: undefined;
  number?: undefined;
  file?: undefined;
}

/** One thing a search found, which the reader reads now. */
export type SearchHit = BlockHit | PaperHit;

/** What a search asks for. */
export interface SearchAsk {
  /** The words, at most `MAX_SEARCH_CHARS` characters; empty finds nothing. */
  query: string;
  /** Where it looks; everywhere when left out. */
  scope?: SearchScope;
  /** One kind only; every kind its scope has when left out. */
  kind?: SearchKind;
  /** How many at most, from 1 to 50; 20 when left out. */
  limit?: number;
}

/** Whether what `ask` finds may be cards: a card number then finds its card. */
export function asksForCards(ask: SearchAsk): boolean {
  const scope = ask.scope ?? 'all';
  return (scope === 'all' || scope === 'boards') && (ask.kind === undefined || ask.kind === 'card');
}

/** The most characters the words of a search may have. */
export const MAX_SEARCH_CHARS = 200;

export interface ContentSearch {
  /** Whether the bodies of cards and pages can be searched here at all. */
  enabled(): Promise<boolean>;
  /**
   * The cards and pages of the workspace the reader has a role on (an open
   * board not joined is not searched) whose title and body, or a file they
   * show, hold every word, and the papers of the library the reader reads;
   * the best first. Templates are not found.
   */
  find(workspaceId: string, ask: SearchAsk): Promise<SearchHit[]>;
}

/** Where a backend searches the bodies of its cards and pages. */
export interface ContentSearchOfBackend {
  readonly search: ContentSearch;
}
