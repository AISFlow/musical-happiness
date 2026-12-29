/**
 * What of today's list a day can be planned from: the cards due and overdue,
 * the units, the reviews, the meetings and the routines of one workspace. The
 * others' are left out, so that a plan never shows the name of something of
 * the reader's own space while a shared one is open.
 */
import { dateOfInstant, type CalendarDate } from './dates.ts';
import type { AmountUnit } from './course-schedule.ts';
import { wallTimeOf } from './date-entry.ts';
import { blockKey, MAX_DURATION_MIN, STEP_MIN, type PlanKind } from './today-time-blocks.ts';

interface InWorkspace {
  readonly workspace: { readonly workspaceId: string };
}

/** Today's list, as much of it as a plan is made from (`AccountToday`). */
export interface PlanSource {
  readonly cards: readonly (InWorkspace & {
    readonly cardId: string;
    readonly boardId: string;
    readonly boardTitle: string;
    readonly title: string;
    readonly overdueDays: number;
  })[];
  readonly units: readonly (InWorkspace & {
    readonly unitId: string;
    readonly courseId: string;
    readonly courseTitle: string;
    readonly title: string;
    readonly amount?: number | null;
    readonly amountUnit?: AmountUnit | null;
  })[];
  readonly reviews: readonly (InWorkspace & {
    readonly id: string;
    readonly unitId: string;
    readonly containerId: string;
    readonly courseTitle: string;
    readonly unitTitle: string;
    readonly overdueDays: number;
  })[];
  readonly meetings: readonly (InWorkspace & {
    readonly meetingId: string;
    readonly containerId: string;
    readonly courseTitle: string;
    readonly title: string;
    readonly startsAt: number;
    readonly endsAt?: number | null;
  })[];
}

export interface PlanRoutine {
  readonly id: string;
  readonly title: string;
  readonly done: boolean;
}

/** What a focus is on: the same names as a time entry's target, and none of its title. */
export interface FocusTarget {
  readonly kind: 'card' | 'unit' | 'meeting' | 'routine';
  readonly workspaceId: string;
  /** The board or the course; empty for a routine. */
  readonly containerId: string;
  readonly refId: string;
}

export interface PlanItem {
  readonly key: string;
  readonly kind: PlanKind;
  readonly refId: string;
  /** Empty where whoever made it gave it none: the screen says so in its language. */
  readonly title: string;
  /** The board or the course it is in; empty for a routine. */
  readonly place: string;
  readonly overdue: boolean;
  /** Done already today: it names its block still, and is not offered to plan. */
  readonly done: boolean;
  readonly durationMin: number;
  /** When it starts, for a meeting of today. */
  readonly startMin?: number;
  readonly target: FocusTarget;
}

/** How long a thing is planned for until the reader says otherwise, in minutes. */
const DEFAULT_MIN: Record<PlanKind, number> = {
  card: 30,
  unit: 45,
  review: 15,
  meeting: 60,
  routine: 15,
};

const MINUTE_MS = 60_000;

/** A lecture is planned for as long as it runs, to the nearest step of the plan. */
function unitMinutes({ amount, amountUnit }: PlanSource['units'][number]): number {
  if (amountUnit !== 'minutes' || !Number.isFinite(amount) || (amount ?? 0) <= 0) {
    return DEFAULT_MIN.unit;
  }
  const steps = Math.round((amount ?? 0) / STEP_MIN) * STEP_MIN;
  return Math.min(MAX_DURATION_MIN, Math.max(STEP_MIN, steps));
}

/** The minute of the day a moment is, on the clock of `timeZone`. */
export function minuteOfDay(instant: number, timeZone: string): number {
  const { hour, minute } = wallTimeOf(instant, timeZone);
  return hour * 60 + minute;
}

export function planItems(
  source: PlanSource,
  routines: readonly PlanRoutine[],
  { workspaceId, today, timeZone }: { workspaceId: string; today: CalendarDate; timeZone: string },
): readonly PlanItem[] {
  const here = <T extends InWorkspace>(items: readonly T[]): T[] =>
    items.filter((item) => item.workspace.workspaceId === workspaceId);
  const item = (
    kind: PlanKind,
    refId: string,
    rest: Pick<PlanItem, 'title' | 'place'> & Partial<PlanItem>,
    target: Omit<FocusTarget, 'workspaceId'>,
  ): PlanItem => ({
    key: blockKey({ kind, refId }),
    kind,
    refId,
    overdue: false,
    done: false,
    durationMin: DEFAULT_MIN[kind],
    ...rest,
    target: { ...target, workspaceId },
  });
  return [
    ...here(source.meetings)
      .filter((meeting) => dateOfInstant(meeting.startsAt, timeZone) === today)
      .map((meeting) =>
        item(
          'meeting',
          meeting.meetingId,
          {
            title: meeting.title,
            place: meeting.courseTitle,
            startMin: minuteOfDay(meeting.startsAt, timeZone),
            durationMin: meeting.endsAt
              ? Math.max(0, Math.round((meeting.endsAt - meeting.startsAt) / MINUTE_MS))
              : DEFAULT_MIN.meeting,
          },
          { kind: 'meeting', containerId: meeting.containerId, refId: meeting.meetingId },
        ),
      ),
    ...here(source.cards).map((card) =>
      item(
        'card',
        card.cardId,
        { title: card.title, place: card.boardTitle, overdue: card.overdueDays > 0 },
        { kind: 'card', containerId: card.boardId, refId: card.cardId },
      ),
    ),
    ...here(source.units).map((unit) =>
      item(
        'unit',
        unit.unitId,
        { title: unit.title, place: unit.courseTitle, durationMin: unitMinutes(unit) },
        { kind: 'unit', containerId: unit.courseId, refId: unit.unitId },
      ),
    ),
    ...here(source.reviews).map((review) =>
      item(
        'review',
        review.id,
        { title: review.unitTitle, place: review.courseTitle, overdue: review.overdueDays > 0 },
        { kind: 'unit', containerId: review.containerId, refId: review.unitId },
      ),
    ),
    ...routines.map((routine) =>
      item(
        'routine',
        routine.id,
        { title: routine.title, place: '', done: routine.done },
        { kind: 'routine', containerId: '', refId: routine.id },
      ),
    ),
  ];
}
