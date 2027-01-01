/**
 * Pure URL route parsing and formatting for the app (`router.svelte.ts`),
 * modeled as a `kind`-discriminated union (`Route`).
 */
import { readBasePath } from '$lib/chunk-reload.svelte.ts';
import { buildUrl, type ContainerPlace } from '$lib/logic/urls.ts';
import { assertNeverContainerKind } from '$lib/logic/wire.ts';

import { coursePath, courseRoute, type CourseRoute, type CourseTab } from './course-route.ts';
import { sitePath, siteRouteOf, type SiteRoute } from './site-route.ts';
import { tokenPath, tokenRoute, type TokenRoute } from './token-route.ts';
import { tripPath, tripRoute, type TripRoute, type TripTab } from './trip-route.ts';
import { diaryYear, journalPath, journalRoute, workspaceRoute } from './workspace-route.ts';
import type { JournalRoute } from './workspace-route.ts';

export { readBasePath };
export type { CourseTab, TripTab };

export type Route =
  | { readonly kind: 'home' }
  | { readonly kind: 'unknown'; readonly shared?: true }
  | { readonly kind: 'passwordForgot' }
  | { readonly kind: 'passwordReset' }
  | { readonly kind: 'emailVerify' }
  | { readonly kind: 'emailConfirm' }
  | { readonly kind: 'emailRevert' }
  | TokenRoute
  | SiteRoute
  | { readonly kind: 'invite'; readonly invitation?: string }
  | { readonly kind: 'org'; readonly orgId: string }
  | { readonly kind: 'operatorAdmin' }
  | { readonly kind: 'meTime' }
  | { readonly kind: 'todayHub'; readonly workspaceId?: string }
  | {
      readonly kind: 'shared';
      readonly boardId: string;
      readonly viewId?: string;
      readonly cardId?: string;
      readonly readToken: string;
    }
  | { readonly kind: 'workspace'; readonly workspaceId: string }
  | {
      readonly kind: 'board';
      readonly workspaceId: string;
      readonly boardId: string;
      readonly viewId?: string;
      readonly cardId?: string;
    }
  | {
      readonly kind: 'wiki';
      readonly workspaceId: string;
      readonly wikiId: string;
      readonly pageId?: string;
    }
  | {
      readonly kind: 'diary';
      readonly workspaceId: string;
      readonly diaryId: string;
      readonly monthDay?: string;
      readonly year?: string;
    }
  | JournalRoute
  | CourseRoute
  | TripRoute
  | { readonly kind: 'learningToday'; readonly workspaceId: string }
  | { readonly kind: 'reviewsToday'; readonly workspaceId: string }
  /** A file of a board, wiki, course or diary open in the document studio, over the whole window. */
  | {
      readonly kind: 'studio';
      readonly workspaceId: string;
      readonly containerId: string;
      readonly fileId: string;
    }
  | { readonly kind: 'graph'; readonly workspaceId: string }
  /** The routines of a workspace: habits and metrics, their grass and the team's. */
  | { readonly kind: 'routines'; readonly workspaceId: string }
  | { readonly kind: 'my-work'; readonly workspaceId: string }
  | { readonly kind: 'migrate'; readonly workspaceId: string }
  /** The goals of a workspace, and the one selected. */
  | { readonly kind: 'goals'; readonly workspaceId: string; readonly goalId?: string }
  /** The taste and place catalogs of the workspace. */
  | { readonly kind: 'catalog'; readonly workspaceId: string }
  | { readonly kind: 'workspaceModule'; readonly workspaceId: string; readonly slug: string }
  /** The reader of a shared workspace, with an item open (`?item=`). */
  | { readonly kind: 'reader'; readonly workspaceId: string; readonly readerItemId?: string }
  /** The paper library of the workspace. */
  | { readonly kind: 'library'; readonly workspaceId: string };

/**
 * Shorthand accepted by `settled`, `routePath`, and `Router` navigation methods
 * alongside any concrete `Route` variant.
 */
export interface RouteFields {
  readonly kind?: Route['kind'] | undefined;
  readonly passwordReset?: boolean | undefined;
  readonly passwordForgot?: boolean | undefined;
  readonly emailVerify?: boolean | undefined;
  readonly emailConfirm?: boolean | undefined;
  readonly emailRevert?: boolean | undefined;
  readonly orgId?: string | undefined;
  readonly operatorAdmin?: boolean | undefined;
  readonly meTime?: boolean | undefined;
  readonly todayHub?: boolean | undefined;
  readonly workspaceId?: string | undefined;
  readonly boardId?: string | undefined;
  readonly viewId?: string | undefined;
  readonly cardId?: string | undefined;
  readonly wikiId?: string | undefined;
  readonly pageId?: string | undefined;
  readonly diaryId?: string | undefined;
  readonly monthDay?: string | undefined;
  readonly year?: string | undefined;
  readonly journalId?: string | undefined;
  readonly entryId?: string | undefined;
  readonly courseId?: string | undefined;
  readonly unitId?: string | undefined;
  readonly courseTab?: Exclude<CourseTab, 'units'> | undefined;
  readonly meetingId?: string | undefined;
  readonly tripId?: string | undefined;
  readonly tripTab?: TripTab | undefined;
  readonly tripNote?: string | undefined;
  readonly reviewsToday?: boolean | undefined;
  readonly learningToday?: boolean | undefined;
  readonly invitation?: string | undefined;
  readonly readToken?: string | undefined;
  readonly formToken?: string | undefined;
  readonly bookToken?: string | undefined;
  readonly shared?: boolean | undefined;
  /** With `fileId`, the container of a file open in the document studio. */
  readonly containerId?: string | undefined;
  readonly fileId?: string | undefined;
  readonly slug?: string | undefined;
  /** With `kind: 'goals'`, the goal selected. */
  readonly goalId?: string | undefined;
  /** With `kind: 'reader'`, the item open in the reader. */
  readonly readerItemId?: string | undefined;
}

export type RouteTarget = Route | RouteFields;

export const NOWHERE: Route = { kind: 'home' };

/** The screens that stand alone, each at the path of an address of its own. */
const ALONE = {
  passwordForgot: '/forgot-password',
  passwordReset: '/reset-password',
  emailVerify: '/verify-email',
  emailConfirm: '/confirm-email',
  emailRevert: '/revert-email',
  operatorAdmin: '/admin',
  meTime: '/me/time',
  todayHub: '/today',
} as const;
const STANDALONE = Object.keys(ALONE) as (keyof typeof ALONE)[];

/** What a workspace has one of, at `/w/{workspace}/{kind}`. */
const SECTIONS = ['graph', 'my-work', 'catalog', 'routines', 'migrate', 'library'] as const;

/**
 * In the place of a view in an address, where the view is not known (a card
 * of a board that is not open): the page shows the board's first view, as
 * for any view that is not there, and keeps the card.
 */
export const ANY_VIEW = '-';

/** Whether `route` is under `/shared` (valid or malformed), shown by `SharedApp`. */
export function isSharedRoute(route: Route): boolean {
  return route.kind === 'shared' || (route.kind === 'unknown' && route.shared === true);
}

/** The workspace `route` is scoped to, if any; `/today?ws=` only asks for one (`restorableWorkspace`). */
export function workspaceIdOf(route: Route): string | undefined {
  return 'workspaceId' in route && route.kind !== 'todayHub' ? route.workspaceId : undefined;
}

/** The board, wiki, diary or course `route` shows. */
export function shownContainerId(route: Route): string | undefined {
  switch (route.kind) {
    case 'board':
    case 'shared':
      return route.boardId;
    case 'wiki':
      return route.wikiId;
    case 'diary':
      return route.diaryId;
    case 'journal':
      return route.journalId;
    case 'course':
      return route.courseId;
    case 'trip':
      return route.tripId;
    default:
      return undefined;
  }
}

/** The card `route` opens over a board, if any. */
export function cardIdOf(route: Route): string | undefined {
  return route.kind === 'board' || route.kind === 'shared' ? route.cardId : undefined;
}

/** The hub of today, asked for in the workspace `ws` where that can be an identifier at all. */
const todayRoute = (ws: string | null | undefined): Route =>
  ws && /^[\w-]{1,128}$/u.test(ws) ? { kind: 'todayHub', workspaceId: ws } : { kind: 'todayHub' };

/** The part of a route on a board: a view of it, and a card only on a view. */
function onBoard(boardId: string, viewId: string | undefined, cardId: string | undefined) {
  if (!viewId) return { boardId };
  return cardId ? { boardId, viewId, cardId } : { boardId, viewId };
}

/** The route of a public link: a board, then a view and a card, and the read token. */
function sharedRoute(segments: string[], search: string): Route {
  const [boardId, viewId, cardId, ...rest] = segments;
  const readToken = new URLSearchParams(search).get('r');
  if (!boardId || !readToken || rest.length > 0) return { kind: 'unknown', shared: true };
  return { kind: 'shared', ...onBoard(boardId, viewId, cardId), readToken };
}

/**
 * The route an address stands for. `pathname` is the whole path, base path
 * included; `search` the query, where a public link has its read token.
 */
export function parseRoute(pathname: string, basePath: string, search = ''): Route {
  const prefix = basePath === '' ? '' : `/${basePath}`;
  if (prefix !== '' && pathname !== prefix && !pathname.startsWith(`${prefix}/`)) {
    return { kind: 'unknown' };
  }
  const segments = pathname
    .slice(prefix.length)
    .split('/')
    .filter((segment) => segment !== '')
    .map((segment) => {
      try {
        return decodeURIComponent(segment);
      } catch {
        return segment;
      }
    });
  if (segments.length === 0) return NOWHERE;
  const path = pathOf(segments);
  const alone = STANDALONE.find((kind) => ALONE[kind] === path);
  if (alone === 'todayHub') return todayRoute(new URLSearchParams(search).get('ws'));
  if (alone) return { kind: alone };
  const token = tokenRoute(segments);
  if (token) return token;
  const [first, second, ...rest] = segments;
  if (first === 's') return siteRouteOf(segments);
  if (first === 'shared') return sharedRoute(segments.slice(1), search);
  if (first === 'invite' && rest.length === 0) {
    return second ? { kind: 'invite', invitation: second } : { kind: 'invite' };
  }
  if (first === 'org' && second && rest.length === 0) return { kind: 'org', orgId: second };
  return workspaceRoute(segments, search);
}

/**
 * Normalizes a `RouteTarget` so each part stands only under the one before it
 * (a card only on a view, a view only on a board, a board only in a workspace),
 * and standalone screens stand alone.
 */
export function settled(target: RouteTarget): Route {
  const route = target as RouteFields;
  const alone = STANDALONE.find((kind) => route.kind === kind || route[kind]);
  if (alone === 'todayHub') return todayRoute(route.workspaceId);
  if (alone) return { kind: alone };
  if (route.formToken) return { kind: 'form', formToken: route.formToken };
  if (route.bookToken) return { kind: 'book', bookToken: route.bookToken };
  if (route.kind === 'site') return target as Route;
  if (route.kind === 'invite' || route.invitation !== undefined) {
    return route.invitation ? { kind: 'invite', invitation: route.invitation } : { kind: 'invite' };
  }
  if (route.orgId) return { kind: 'org', orgId: route.orgId };
  if (route.readToken) {
    if (!route.boardId) return NOWHERE;
    const { boardId, viewId, cardId, readToken } = route;
    return { kind: 'shared', ...onBoard(boardId, viewId, cardId), readToken };
  }
  const workspaceId = route.workspaceId || undefined;
  if (!workspaceId) return NOWHERE;
  if (route.containerId && route.fileId) {
    return { kind: 'studio', workspaceId, containerId: route.containerId, fileId: route.fileId };
  }
  if (route.wikiId) {
    const pageId = route.pageId || undefined;
    return { kind: 'wiki', workspaceId, wikiId: route.wikiId, ...(pageId ? { pageId } : {}) };
  }
  if (route.diaryId) {
    const monthDay = route.monthDay || undefined;
    const year = monthDay ? diaryYear(route.year) : undefined;
    return {
      kind: 'diary',
      workspaceId,
      diaryId: route.diaryId,
      ...(monthDay ? { monthDay } : {}),
      ...(year ? { year } : {}),
    };
  }
  if (route.journalId) return journalRoute(workspaceId, route.journalId, route.entryId);
  if (route.courseId) return courseRoute(workspaceId, route.courseId, route);
  if (route.tripId) return tripRoute(workspaceId, route.tripId, route.tripTab, route.tripNote);
  if (route.kind === 'reviewsToday' || route.reviewsToday) {
    return { kind: 'reviewsToday', workspaceId };
  }
  if (route.kind === 'learningToday' || route.learningToday) {
    return { kind: 'learningToday', workspaceId };
  }
  const section = SECTIONS.find((kind) => kind === route.kind);
  if (section) return { kind: section, workspaceId };
  if (route.kind === 'workspaceModule' && route.slug) {
    return { kind: 'workspaceModule', workspaceId, slug: route.slug };
  }
  if (route.kind === 'goals') {
    const goalId = route.goalId || undefined;
    return { kind: 'goals', workspaceId, ...(goalId ? { goalId } : {}) };
  }
  if (route.kind === 'reader') {
    const readerItemId = route.readerItemId || undefined;
    return { kind: 'reader', workspaceId, ...(readerItemId ? { readerItemId } : {}) };
  }
  if (route.boardId) {
    return { kind: 'board', workspaceId, ...onBoard(route.boardId, route.viewId, route.cardId) };
  }
  return { kind: 'workspace', workspaceId };
}

/** The route of a board, wiki, diary or course (`kind`). */
export function placeRoute(container: ContainerPlace): Route {
  const { workspaceId, id, kind } = container;
  switch (kind) {
    case 'board':
      return { kind: 'board', workspaceId, boardId: id };
    case 'wiki':
      return { kind: 'wiki', workspaceId, wikiId: id };
    case 'diary':
      return { kind: 'diary', workspaceId, diaryId: id };
    case 'course':
      return { kind: 'course', workspaceId, courseId: id };
    case 'trip':
      return { kind: 'trip', workspaceId, tripId: id };
    case 'journal':
      return { kind: 'journal', workspaceId, journalId: id };
    default:
      return assertNeverContainerKind(kind);
  }
}

/** A path of `parts`, those that are there. */
function pathOf(parts: readonly (string | undefined)[]): string {
  return `/${parts.flatMap((part) => (part === undefined ? [] : [encodeURIComponent(part)])).join('/')}`;
}

/** The address of a route, from the root of the site. */
export function routePath(target: RouteTarget, basePath: string): string {
  const next = settled(target);
  switch (next.kind) {
    case 'form':
    case 'book':
      return tokenPath(next, basePath);
    case 'trip':
      return tripPath(next, basePath);
    case 'journal':
      return journalPath(next, basePath);
    case 'course':
      return coursePath(next, basePath);
    default:
      return buildUrl(addressOf(next), basePath);
  }
}

/** The path of a route under the base path, and its query. */
function addressOf(
  next: Exclude<Route, TokenRoute | TripRoute | JournalRoute | CourseRoute>,
): string {
  const under = (...parts: (string | undefined)[]): string =>
    pathOf(['w', workspaceIdOf(next), ...parts]);
  switch (next.kind) {
    case 'home':
    case 'unknown':
      return '/';
    case 'site':
      return sitePath(next);
    case 'invite':
      return pathOf(['invite', next.invitation]);
    case 'org':
      return pathOf(['org', next.orgId]);
    case 'shared':
      return `${pathOf(['shared', next.boardId, next.viewId, next.cardId])}?r=${encodeURIComponent(next.readToken)}`;
    case 'workspace':
      return under();
    case 'reviewsToday':
      return under('learning', 'reviews', 'today');
    case 'learningToday':
      return under('learning', 'today');
    case 'studio':
      return under('containers', next.containerId, 'files', next.fileId, 'studio');
    case 'workspaceModule':
      return under(next.slug);
    case 'goals':
      return under('goals', next.goalId);
    case 'reader': {
      const { readerItemId: item } = next;
      return under('reader') + (item ? `?item=${encodeURIComponent(item)}` : '');
    }
    case 'board':
      return under('boards', next.boardId, next.viewId, next.cardId);
    case 'wiki':
      return under('wikis', next.wikiId, next.pageId);
    case 'diary':
      return (
        under('diaries', next.diaryId, next.monthDay) + (next.year ? `?year=${next.year}` : '')
      );
    case 'graph':
    case 'my-work':
    case 'catalog':
    case 'routines':
    case 'migrate':
    case 'library':
      return under(next.kind);
    case 'todayHub':
      return ALONE.todayHub + (next.workspaceId ? `?ws=${next.workspaceId}` : '');
    default:
      return ALONE[next.kind];
  }
}

/** Structural equality over discriminated `Route` variants via normalized path+query. */
export function sameRoute(a: Route, b: Route): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === 'unknown' && b.kind === 'unknown') return a.shared === b.shared;
  return routePath(a, '') === routePath(b, '');
}
