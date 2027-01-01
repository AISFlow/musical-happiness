/**
 * Where the reader was going when a sign-in through a provider took them
 * away: kept for the tab while the browser is at the provider, and taken
 * when it comes back to the root, which is where the server sends it.
 *
 * Only a path of this site is kept and taken, and only for a while: a
 * sign-in that never came back does not send a later visit somewhere old.
 */
import { readStoredJson, writeStored } from '$lib/device-storage.ts';
import { buildUrl } from '$lib/logic/urls.ts';

import { isSharedRoute, parseRoute, type Router } from './router.svelte.ts';

const KEY = 'fvoci:return-to';

/** How long a sign-in may take to come back: longer than the server lets it (ten minutes). */
const KEPT_FOR = 15 * 60 * 1000;

/** A path of this site, and its query: not another site's address, however written. */
function isOwnPath(path: unknown): path is string {
  return typeof path === 'string' && /^\/(?![/\\])/.test(path) && !path.includes('\\');
}

/** Keeps the path, and its query, for the tab; without storage the reader comes back to the root. */
export function keepReturn(path: string, now: number = Date.now()): void {
  if (isOwnPath(path)) writeStored(KEY, JSON.stringify({ path, at: now }), 'session');
}

/** The path kept, once: it is forgotten as it is read. */
export function takeReturn(now: number = Date.now()): string | undefined {
  const kept = readStoredJson(KEY, 'session');
  writeStored(KEY, null, 'session');
  if (typeof kept !== 'object' || kept === null) return undefined;
  const { path, at } = kept as Record<string, unknown>;
  if (!isOwnPath(path) || typeof at !== 'number') return undefined;
  return now - at >= 0 && now - at < KEPT_FOR ? path : undefined;
}

/**
 * Back from a provider, the browser is at the root (`cameBack` its query): the
 * reader goes on to where they were when they left for it, if that is a page of
 * the app.
 */
export function resume(router: Router, cameBack: URLSearchParams): void {
  const kept = takeReturn();
  // What the page was told once (a provider connected, the account asked to be deleted) is not told again.
  if (cameBack.has('oidc_linked') || cameBack.has('account_leaving')) {
    history.replaceState(null, '', location.pathname);
  }
  if (kept === undefined || router.route.kind !== 'home') return;
  const query = kept.indexOf('?');
  const [path, search] = query < 0 ? [kept] : [kept.slice(0, query), kept.slice(query)];
  const route = parseRoute(path, router.basePath, search);
  if (route.kind === 'invite') {
    location.replace(
      route.invitation ? router.inviteHref(route.invitation) : buildUrl('/invite', router.basePath),
    );
  } else if (route.kind !== 'unknown' && !isSharedRoute(route)) {
    router.go(route, { replace: true });
  }
}

const SITE_KEY = 'fvoci:return-to-site';

/**
 * Keeps a published site's page (`/s/...`) for the tab, for a reader who leaves it to
 * sign in and copy the site: signed in, by a password or a provider, they come back.
 */
export function keepSiteReturn(path: string, now: number = Date.now()): void {
  if (isOwnPath(path)) writeStored(SITE_KEY, JSON.stringify({ path, at: now }), 'session');
}

/**
 * Signed in, the reader goes back to the site's page kept for them, if it is one. The page is
 * loaded anew, as a site has an entry of its own (`main.ts`), at the address of the route read
 * out of what was kept, never at the kept text itself.
 */
export function returnToSite(router: Router, now: number = Date.now()): void {
  const kept = readStoredJson(SITE_KEY, 'session');
  writeStored(SITE_KEY, null, 'session');
  if (typeof kept !== 'object' || kept === null) return;
  const { path, at } = kept as Record<string, unknown>;
  if (!isOwnPath(path) || typeof at !== 'number' || now - at < 0 || now - at >= KEPT_FOR) return;
  const route = parseRoute(path, router.basePath);
  if (route.kind === 'site') router.restart(route);
}
