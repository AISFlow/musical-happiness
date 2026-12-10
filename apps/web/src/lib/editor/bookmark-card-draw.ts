/**
 * A bookmark card drawn and checked without the editor: what the read-only view
 * (`render-blocks.ts`) and the editor's node view (`bookmark-card.ts`) share.
 *
 * Nothing here imports the editor, so a body read on a board, in a comment or by a
 * public link does not fetch it (`render-imports.test.ts`). A card is drawn as text
 * only, and it shows no picture of the page it names: no address of another site is
 * ever fetched by the reader's browser.
 */
import { LINK_ATTRIBUTES } from './drawing.ts';
import type { DocNode } from './schema.ts';
import {
  BOOKMARK_DESCRIPTION_MAX,
  BOOKMARK_DOMAIN_MAX,
  BOOKMARK_SITE_NAME_MAX,
  BOOKMARK_TITLE_MAX,
  isWebUrl,
} from './schema-rules.ts';

export const BOOKMARK_CARD = 'bookmarkCard';

export interface BookmarkCardAttrs {
  url: string;
  domain: string;
  title: string;
  description?: string | null | undefined;
  siteName?: string | null | undefined;
}

export type UnfurlBookmarkFn = (url: string) => Promise<BookmarkCardAttrs>;

/**
 * One line of `raw` at most `max` UTF-16 units long, as the allowlist counts a card's
 * text: cut between whole characters, never inside a surrogate pair, with an ellipsis
 * as its last unit when cut.
 */
function clampText(raw: unknown, max: number): string {
  if (typeof raw !== 'string' || max <= 0) return '';
  const collapsed = raw.replace(/\s+/g, ' ').trim();
  if (collapsed.length <= max) return collapsed;
  let kept = '';
  for (const char of collapsed) {
    if (kept.length + char.length > max - 1) break;
    kept += char;
  }
  return `${kept}…`;
}

export function sanitizeBookmarkAttrs(input: BookmarkCardAttrs): BookmarkCardAttrs | undefined {
  if (!isWebUrl(input.url)) return undefined;
  const domain = clampText(input.domain, BOOKMARK_DOMAIN_MAX).toLowerCase();
  if (domain === '') return undefined;
  const title = clampText(input.title, BOOKMARK_TITLE_MAX) || domain;
  const description = clampText(input.description, BOOKMARK_DESCRIPTION_MAX);
  const siteName = clampText(input.siteName, BOOKMARK_SITE_NAME_MAX);
  return {
    url: input.url,
    domain,
    title,
    description: description !== '' ? description : null,
    siteName: siteName !== '' ? siteName : null,
  };
}

/** Builds a clean domain-only fallback card when unfurl is unavailable or refused. */
export function fallbackBookmarkOf(rawUrl: string): BookmarkCardAttrs | undefined {
  const trimmed = rawUrl.trim();
  if (trimmed === '' || /\s/.test(trimmed)) return undefined;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return undefined;
    if (parsed.username !== '' || parsed.password !== '') return undefined;
    const href = parsed.href;
    const domain = parsed.hostname.toLowerCase().slice(0, BOOKMARK_DOMAIN_MAX);
    if (!isWebUrl(href) || domain === '') return undefined;
    return { url: href, domain, title: domain, description: null, siteName: null };
  } catch {
    return undefined;
  }
}

/** Resolves `rawUrl` via `unfurl`, falling back to a domain card on any failure. */
export async function resolveBookmark(
  rawUrl: string,
  unfurl?: UnfurlBookmarkFn,
): Promise<BookmarkCardAttrs | undefined> {
  const fallback = fallbackBookmarkOf(rawUrl);
  if (!fallback) return undefined;
  if (!unfurl) return fallback;
  try {
    const metadata = await unfurl(fallback.url);
    return sanitizeBookmarkAttrs(metadata) ?? fallback;
  } catch {
    return fallback;
  }
}

/** Draws a card for reading (`render-blocks.ts`, `BodyView`), or nothing for one that is not whole. */
export function drawBookmarkCard(page: Document, node: DocNode): HTMLElement | undefined {
  const url = typeof node.attrs?.url === 'string' ? node.attrs.url : '';
  const domain = typeof node.attrs?.domain === 'string' ? node.attrs.domain : '';
  const title = typeof node.attrs?.title === 'string' ? node.attrs.title : '';
  if (!isWebUrl(url) || domain === '' || title === '') return undefined;
  const description = typeof node.attrs?.description === 'string' ? node.attrs.description : '';
  const siteName = typeof node.attrs?.siteName === 'string' ? node.attrs.siteName : '';

  const root = page.createElement('div');
  root.className = 'doc-bookmark-card';
  root.setAttribute('data-bookmark-card', '');
  fillBookmarkCardDom(page, root, { url, domain, title, description, siteName });
  return root;
}

/** Fills `root` with the card's link, title, description and domain, as text only. */
export function fillBookmarkCardDom(
  page: Document,
  root: HTMLElement,
  attrs: Required<Record<'url' | 'domain' | 'title' | 'description' | 'siteName', string>>,
): void {
  const link = page.createElement('a');
  link.className = 'doc-bookmark-card-link';
  for (const [k, v] of Object.entries(LINK_ATTRIBUTES)) link.setAttribute(k, v);
  link.setAttribute('href', attrs.url);

  const titleEl = page.createElement('span');
  titleEl.className = 'doc-bookmark-card-title';
  titleEl.textContent = attrs.title;
  link.append(titleEl);

  if (attrs.description !== '') {
    const descEl = page.createElement('span');
    descEl.className = 'doc-bookmark-card-description';
    descEl.textContent = attrs.description;
    link.append(descEl);
  }

  const metaEl = page.createElement('span');
  metaEl.className = 'doc-bookmark-card-meta';
  const domainEl = page.createElement('span');
  domainEl.className = 'doc-bookmark-card-domain';
  domainEl.textContent = attrs.domain;
  metaEl.append(domainEl);

  if (attrs.siteName !== '' && attrs.siteName.toLowerCase() !== attrs.domain.toLowerCase()) {
    const siteEl = page.createElement('span');
    siteEl.className = 'doc-bookmark-card-site';
    siteEl.textContent = attrs.siteName;
    metaEl.append(siteEl);
  }
  link.append(metaEl);
  root.replaceChildren(link);
}
