/**
 * The wiki and the course a public link opens (`SharedBackend`), as their stores ask for them:
 * the tree, and one page or unit of it at a time.
 */
import type { Courses } from '../state/course-types.ts';
import type { Wikis } from '../state/wiki-types.ts';

import type { Schemas } from './convert.ts';
import { unitDetailOf, unitOf } from './courses.ts';
import type { SharedLink } from './shared-link.ts';
import { nothing, refused, UNVERSIONED } from './shared-nothing.ts';
import { SHARED_UNIT_REVIEWS } from './unit-reviews.ts';
import { pageDetailOf, pageOf } from './wikis.ts';

/**
 * A wiki's link reads its tree and its pages, naming nobody, and nothing
 * else of a wiki (no comments, no versions, no trash, no other wiki);
 * nothing is changed.
 */
export const sharedWiki = (link: SharedLink): Wikis => ({
  wikis: nothing,
  pages: async (wikiId) => {
    link.only(wikiId);
    const nodes = await link.read<Schemas['PageNode'][]>('/pages');
    return nodes.map((node) => pageOf(node, wikiId));
  },
  page: async (wikiId, pageId) => {
    link.only(wikiId);
    return pageDetailOf(await link.read<Schemas['Page']>('/pages/{pageId}', { pageId }));
  },
  comments: nothing,
  createComment: refused,
  patchComment: refused,
  deleteComment: refused,
  restoreComment: refused,
  commentVersions: nothing,
  bodyVersions: UNVERSIONED,
  deletedPages: nothing,
  createWiki: refused,
  createPage: refused,
  importDocumentPage: refused,
  patchPage: refused,
  deletePage: refused,
  restorePage: refused,
  movePage: refused,
  duplicatePage: refused,
});

/**
 * A course's link reads its outline and its units, naming nobody, and nothing
 * else of a course (no comments, no versions, no subscriptions, no trash, no
 * other course); nothing is changed.
 */
export const sharedCourse = (link: SharedLink): Courses => ({
  courses: nothing,
  units: async (courseId) => {
    link.only(courseId);
    const nodes = await link.read<Schemas['UnitNode'][]>('/units');
    return nodes.map((node) => unitOf(node, courseId));
  },
  unit: async (courseId, unitId) => {
    link.only(courseId);
    return unitDetailOf(await link.read<Schemas['Unit']>('/units/{unitId}', { unitId }));
  },
  comments: nothing,
  createComment: refused,
  patchComment: refused,
  deleteComment: refused,
  restoreComment: refused,
  commentVersions: nothing,
  bodyVersions: UNVERSIONED,
  watching: nothing,
  watchUnit: refused,
  unwatchUnit: refused,
  deletedUnits: nothing,
  createCourse: refused,
  createUnit: refused,
  patchUnit: refused,
  deleteUnit: refused,
  restoreUnit: refused,
  moveUnit: refused,
  myProgress: nothing,
  putUnitProgress: refused,
  progressSummary: () => Promise.resolve({ totalUnits: 0, members: [] }),
  reviews: SHARED_UNIT_REVIEWS,
  schedule: () =>
    Promise.resolve({
      schedule: null,
      today: '1970-01-01',
      todayCount: 0,
      overdueCount: 0,
      units: [],
    }),
  putSchedule: refused,
  deleteSchedule: refused,
  redistributeSchedule: refused,
  redistributeMySchedule: refused,
  putUnitSchedule: refused,
  learningToday: () => Promise.resolve({ today: '1970-01-01', todayUnits: [], overdueUnits: [] }),
  meetings: {
    list: nothing,
    create: refused,
    patch: refused,
    delete: refused,
    putAttendance: refused,
  },
  exams: {
    list: nothing,
    create: refused,
    patch: refused,
    delete: refused,
    putMyScore: refused,
    deleteMyScore: refused,
    setResultsPublished: refused,
  },
});
