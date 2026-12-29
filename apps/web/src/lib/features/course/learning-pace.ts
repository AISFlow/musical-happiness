/**
 * What the units due today and overdue come to: how many each course has, and how much
 * study they were given, in each unit of it.
 */
import type { AmountUnit, LearningTodayItem } from '$lib/state/course-types.ts';

type PaceItem = Pick<LearningTodayItem, 'courseId' | 'courseTitle' | 'amount' | 'amountUnit'>;

export interface CoursePace {
  readonly courseId: string;
  /** Empty for a course without a name. */
  readonly courseTitle: string;
  readonly overdue: number;
  readonly today: number;
}

export interface AmountTotal {
  /** `null` for amounts that were given no unit. */
  readonly unit: AmountUnit | null;
  readonly total: number;
}

/** The order the units of study are told in; amounts without one come last. */
const UNITS: readonly (AmountUnit | null)[] = ['minutes', 'pages', 'problems', null];

/**
 * The courses of the units by name, so that none moves while units are ticked off; those of
 * one name by their id.
 */
export function coursePaces(
  overdue: readonly PaceItem[],
  today: readonly PaceItem[],
): CoursePace[] {
  const paces = new Map<string, CoursePace>();
  const add = ({ courseId, courseTitle }: PaceItem, kind: 'overdue' | 'today'): void => {
    const pace = paces.get(courseId) ?? { courseId, courseTitle, overdue: 0, today: 0 };
    paces.set(courseId, { ...pace, [kind]: pace[kind] + 1 });
  };
  for (const item of overdue) add(item, 'overdue');
  for (const item of today) add(item, 'today');
  return [...paces.values()].sort(
    (a, b) => a.courseTitle.localeCompare(b.courseTitle) || a.courseId.localeCompare(b.courseId),
  );
}

/** The study amounts of `items` added up by their unit. What is no amount above 0 counts for nothing. */
export function amountTotals(items: readonly PaceItem[]): AmountTotal[] {
  return UNITS.flatMap((unit) => {
    const total = items
      .filter((item) => item.amountUnit === unit)
      .map((item) => item.amount ?? 0)
      .filter((amount) => Number.isFinite(amount) && amount > 0)
      .reduce((sum, amount) => sum + amount, 0);
    return total > 0 ? [{ unit, total }] : [];
  });
}
