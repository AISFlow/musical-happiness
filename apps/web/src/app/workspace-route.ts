/** What follows `/w/{workspace}` in an address: a board, wiki, diary, journal, course, trip, graph, my work, routines, goals, reader, library, module or studio (`route-path.ts`). */
import { buildUrl } from '$lib/logic/urls.ts';

import type { Route } from './route-path.ts';
import { tripAddress } from './trip-route.ts';

/** A journal (`/w/<workspace>/journals/<journal>/<entry>`), at the entry open in it if one is. */
export interface JournalRoute {
  readonly kind: 'journal';
  readonly workspaceId: string;
  readonly journalId: string;
  readonly entryId?: string;
}

/** The route of a journal at an entry, or at none when `entryId` is empty. */
export function journalRoute(
  workspaceId: string,
  journalId: string,
  entryId: string | undefined,
): JournalRoute {
  return { kind: 'journal', workspaceId, journalId, ...(entryId ? { entryId } : {}) };
}

/** The address of the journal `route` names, from the root of the site. */
export function journalPath(route: JournalRoute, basePath: string): string {
  const parts = route.entryId ? [route.journalId, route.entryId] : [route.journalId];
  const rest = parts.map(encodeURIComponent).join('/');
  return buildUrl(`/w/${encodeURIComponent(route.workspaceId)}/journals/${rest}`, basePath);
}

/** Built-in single-segment workspace sections that have dedicated parsers above. */
const RESERVED_SECTIONS = new Set([
  'boards',
  'wikis',
  'diaries',
  'courses',
  'trips',
  'learning',
  'containers',
  'graph',
  'my-work',
  'routines',
  'goals',
  'migrate',
  'catalog',
  'reader',
  'library',
]);

/** A four-digit year (`0001`–`9999`) for a diary page's `?year=YYYY` query; undefined for anything else. */
export function diaryYear(raw: string | null | undefined): string | undefined {
  return raw && /^\d{4}$/.test(raw) && raw !== '0000' ? raw : undefined;
}

/** `/w/{workspace}/containers/{container}/files/{file}/studio`, given what follows `containers`. */
function studioRoute(workspaceId: string, segments: readonly string[]): Route {
  const [containerId, files, fileId, studio, ...rest] = segments;
  if (!containerId || files !== 'files' || !fileId || studio !== 'studio' || rest.length > 0) {
    return { kind: 'unknown' };
  }
  return { kind: 'studio', workspaceId, containerId, fileId };
}

/** The route of `/w/{workspace}/…`, given every segment of the path after the base path and the query. */
export function workspaceRoute(segments: readonly string[], search: string): Route {
  const [w, workspaceId, section, boardId, viewId, cardId, ...rest] = segments;
  if (w !== 'w' || workspaceId === undefined) return { kind: 'unknown' };
  if (section === 'wikis' && boardId !== undefined && cardId === undefined) {
    return {
      kind: 'wiki',
      workspaceId,
      wikiId: boardId,
      ...(viewId !== undefined ? { pageId: viewId } : {}),
    };
  }
  if (section === 'diaries' && boardId !== undefined && cardId === undefined) {
    const rawYear = viewId !== undefined ? new URLSearchParams(search).get('year') : null;
    const year = diaryYear(rawYear);
    return {
      kind: 'diary',
      workspaceId,
      diaryId: boardId,
      ...(viewId !== undefined ? { monthDay: viewId } : {}),
      ...(year ? { year } : {}),
    };
  }
  if (section === 'journals' && boardId !== undefined && cardId === undefined) {
    return journalRoute(workspaceId, boardId, viewId);
  }
  if (section === 'courses' && boardId !== undefined && cardId === undefined) {
    const params = new URLSearchParams(search);
    const rawTab = params.get('tab');
    const courseTab = rawTab === 'meetings' || rawTab === 'exams' ? rawTab : undefined;
    const rawMeeting = courseTab === 'meetings' ? params.get('meeting') : null;
    const meetingId = rawMeeting ? rawMeeting : undefined;
    return {
      kind: 'course',
      workspaceId,
      courseId: boardId,
      ...(viewId !== undefined ? { unitId: viewId } : {}),
      ...(courseTab ? { courseTab } : {}),
      ...(meetingId ? { meetingId } : {}),
    };
  }
  if (section === 'trips') return tripAddress(workspaceId, boardId, viewId, search);
  if (section === 'learning' && boardId === 'today' && viewId === undefined) {
    return { kind: 'learningToday', workspaceId };
  }
  if (section === 'containers') return studioRoute(workspaceId, segments.slice(3));
  if (
    (section === 'graph' ||
      section === 'my-work' ||
      section === 'catalog' ||
      section === 'routines' ||
      section === 'migrate' ||
      section === 'library') &&
    boardId === undefined
  ) {
    return { kind: section, workspaceId };
  }
  if (section === 'goals' && viewId === undefined) {
    return { kind: 'goals', workspaceId, ...(boardId ? { goalId: boardId } : {}) };
  }
  if (section === 'reader' && boardId === undefined) {
    const readerItemId = new URLSearchParams(search).get('item');
    return { kind: 'reader', workspaceId, ...(readerItemId ? { readerItemId } : {}) };
  }
  if (
    section === 'learning' &&
    boardId === 'reviews' &&
    viewId === 'today' &&
    cardId === undefined
  ) {
    return { kind: 'reviewsToday', workspaceId };
  }
  if (
    section !== undefined &&
    !RESERVED_SECTIONS.has(section) &&
    boardId === undefined &&
    rest.length === 0
  ) {
    return { kind: 'workspaceModule', workspaceId, slug: section };
  }
  if ((section !== undefined && section !== 'boards') || rest.length > 0) {
    return { kind: 'unknown' };
  }
  if (boardId === undefined) return { kind: 'workspace', workspaceId };
  return {
    kind: 'board',
    workspaceId,
    boardId,
    ...(viewId !== undefined ? { viewId } : {}),
    ...(cardId !== undefined ? { cardId } : {}),
  };
}
