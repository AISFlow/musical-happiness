/**
 * The addresses a token opens without an account: an intake form's (`/forms/{token}`)
 * and a booking page's of office hours (`/book/{token}`), for `route-path.ts`.
 */
import { buildUrl } from '$lib/logic/urls.ts';

export type TokenRoute =
  /** An intake form's address, filled in without an account. */
  | { readonly kind: 'form'; readonly formToken: string }
  /** A booking page's address, where office hours are booked without an account. */
  | { readonly kind: 'book'; readonly bookToken: string };

/** The route of a path's decoded `segments` where they are such an address. */
export function tokenRoute(segments: readonly string[]): TokenRoute | undefined {
  const [first, token] = segments;
  if (segments.length !== 2 || !token) return undefined;
  if (first === 'forms') return { kind: 'form', formToken: token };
  if (first === 'book') return { kind: 'book', bookToken: token };
  return undefined;
}

/** The address of `route`, from the root of the site. */
export function tokenPath(route: TokenRoute, basePath: string): string {
  return route.kind === 'form'
    ? buildUrl(`/forms/${encodeURIComponent(route.formToken)}`, basePath)
    : buildUrl(`/book/${encodeURIComponent(route.bookToken)}`, basePath);
}
