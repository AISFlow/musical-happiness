/**
 * The address of a published site (`/s/<slug>`) and of a page or a card of it, which
 * anybody reads without an account; its own module, as `route-path.ts` has no room.
 */

/** A published site, and a page or a card of it, read without an account. */
export interface SiteRoute {
  readonly kind: 'site';
  readonly slug: string;
  readonly pageId?: string;
}

/** The site that the segments of a path beginning with `s` name; nothing for any other. */
export function siteRouteOf(segments: readonly string[]): SiteRoute | { readonly kind: 'unknown' } {
  const [, slug, pageId] = segments;
  if (!slug || segments.length > 3) return { kind: 'unknown' };
  return pageId ? { kind: 'site', slug, pageId } : { kind: 'site', slug };
}

/** The path of `route` from the root of the app. */
export function sitePath(route: SiteRoute): string {
  const parts = route.pageId === undefined ? [route.slug] : [route.slug, route.pageId];
  return `/s/${parts.map(encodeURIComponent).join('/')}`;
}
