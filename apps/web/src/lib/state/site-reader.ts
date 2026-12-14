/**
 * A published site (`/s/{slug}`) as its readers reach it: what anybody reads and finds
 * of it without an account, and what a signed-in reader does with it, a copy into a
 * workspace of their own. `src/app/backend.ts` picks what answers.
 */
import { SEARCH } from '$lib/api/contract-bounds.ts';

import type { ContainerKind } from '../logic/wire.ts';

/** A page of a wiki's site, or a card of a board's, as the site lists it. */
export interface SiteListed {
  id: string;
  /** The page or the card it is under; empty at the top. */
  parentId: string;
  order: string;
  title: string;
  icon: string;
}

export interface SiteCard extends SiteListed {
  /** The beginning of the card's text, where the site gives it. */
  preview?: { text: string } | null;
}

/** What a site is: its title, what it lets readers do, and what it lists. */
export interface SiteShell {
  slug: string;
  /** The site's title, or its container's. */
  siteTitle: string;
  siteDescription: string;
  icon: string;
  containerKind: ContainerKind;
  allowSearch: boolean;
  allowTemplateClone: boolean;
  allowIndexing: boolean;
  pages: SiteListed[];
  cards: SiteCard[];
  /** Whether `cards` are all the board's; the first 500 are listed. */
  cardsComplete: boolean;
}

/** A page of the site, or a card of it, with its body. */
export interface SitePage {
  id: string;
  title: string;
  icon: string;
  /** The stored document; `null` for an empty one. */
  body: unknown;
}

/** A page or a card a search of the site found, with some of its text. */
export interface SiteHit {
  id: string;
  title: string;
  snippet: string;
}

/** A workspace a signed-in reader may copy a site into. */
export interface SiteTarget {
  id: string;
  name: string;
  kind: 'shared' | 'personal';
}

/** The most characters a search of a site asks for (the server's bound). */
export const SITE_SEARCH_MAX_CHARS = SEARCH.siteQueryMaxChars;

export interface SiteReader {
  shell(slug: string, signal?: AbortSignal): Promise<SiteShell>;
  page(slug: string, pageId: string, signal?: AbortSignal): Promise<SitePage>;
  /** The pages or cards that hold every word of `q`, the best first. */
  search(slug: string, q: string, signal?: AbortSignal): Promise<SiteHit[]>;
  /** The address of a file of the site, as its pages show it. */
  fileUrl(slug: string, fileId: string): string;
  /**
   * The workspaces of the reader's session a copy may go to (where they work, not as
   * a guest); `undefined` when nobody is signed in.
   */
  targets(): Promise<SiteTarget[] | undefined>;
  /** Copies the site into `workspaceId`; answers the copy's identifier. */
  clone(slug: string, workspaceId: string): Promise<string>;
}
