/**
 * The address of a course (`/w/<workspace>/courses/<course>/<unit>?tab=…&meeting=…`),
 * for `route-path.ts`: the unit open, the tab past the units (`tab`: the schedule, the
 * meetings or the exams), and on the meetings' tab the meeting in focus (`meeting`).
 */
import { buildUrl } from '$lib/logic/urls.ts';

export type CourseTab = 'units' | 'schedule' | 'meetings' | 'exams';

const TABS_PAST_UNITS = ['schedule', 'meetings', 'exams'] as const;

export interface CourseRoute {
  readonly kind: 'course';
  readonly workspaceId: string;
  readonly courseId: string;
  readonly unitId?: string;
  readonly courseTab?: Exclude<CourseTab, 'units'>;
  readonly meetingId?: string;
}

/** What a course's route is asked with, before it settles (`RouteFields` of `route-path.ts`). */
interface CourseFields {
  readonly unitId?: string | undefined;
  readonly courseTab?: string | undefined;
  readonly meetingId?: string | undefined;
}

/** The route of a course: a tab only past the units, a meeting only on the meetings' tab. */
export function courseRoute(
  workspaceId: string,
  courseId: string,
  fields: CourseFields,
): CourseRoute {
  const courseTab = TABS_PAST_UNITS.find((tab) => tab === fields.courseTab);
  const meetingId = courseTab === 'meetings' ? fields.meetingId || undefined : undefined;
  const unitId = fields.unitId || undefined;
  return {
    kind: 'course',
    workspaceId,
    courseId,
    ...(unitId ? { unitId } : {}),
    ...(courseTab ? { courseTab } : {}),
    ...(meetingId ? { meetingId } : {}),
  };
}

export function coursePath(route: CourseRoute, basePath: string): string {
  const rest = [route.courseId, route.unitId]
    .filter((part): part is string => part !== undefined)
    .map(encodeURIComponent);
  const url = buildUrl(
    `/w/${encodeURIComponent(route.workspaceId)}/courses/${rest.join('/')}`,
    basePath,
  );
  if (!route.courseTab) return url;
  const focus =
    route.courseTab === 'meetings' && route.meetingId
      ? `&meeting=${encodeURIComponent(route.meetingId)}`
      : '';
  return `${url}?tab=${encodeURIComponent(route.courseTab)}${focus}`;
}
