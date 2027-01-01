/**
 * A course's plan to take along: the days of its lectures as an iCalendar file, for the
 * calendar of a phone, and as a Markdown checklist, for a note. Both say how long a lecture
 * takes at the pace the learner plays them, in the learner's language.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { parseCalendarDate } from '$lib/logic/dates.ts';
import { icsCalendar } from '$lib/logic/ics.ts';
import {
  dDayLabel,
  roadmapDays,
  studyLoad,
  type ExamDay,
  type LecturePace,
} from '$lib/logic/lecture-pacing.ts';
import { markdownText } from '$lib/logic/view-markdown.ts';
import type { ScheduledUnit } from '$lib/state/course-types.ts';

import { dayWithWeekday, formatAmount, runtimeText } from './course-schedule-labels.ts';

export interface Planner {
  /** The name of the course; empty for one that has none. */
  readonly title: string;
  readonly locale: string;
  readonly today: string;
  readonly pace: LecturePace;
  /** In the order of the outline. */
  readonly units: readonly ScheduledUnit[];
  /** With their distance from today. */
  readonly exams: readonly ExamDay[];
  /** The chapter a unit is in; empty for one in none. */
  readonly chapterOf: (unit: ScheduledUnit) => string;
}

export const plannerTitle = ({ title }: Pick<Planner, 'title'>): string =>
  m.course_plan_export_title({ title: title || m.course_untitled() });

/** `58 min (1.4x: 42 min)`, `32 pages`; empty for a unit without an amount. */
export function lengthText(unit: ScheduledUnit, pace: LecturePace): string {
  if (unit.amountUnit !== 'minutes') return formatAmount(unit.amount, unit.amountUnit);
  const load = studyLoad([unit], pace);
  return load.timed > 0 ? runtimeText(load, pace) : '';
}

/** The units the calendar file has: the ones with a day. */
const datedUnits = ({ units }: Pick<Planner, 'units'>) =>
  units.flatMap((unit) => {
    const date = parseCalendarDate(unit.effectiveDate ?? '');
    return date ? [{ unit, date }] : [];
  });

/** Whether there is anything for a calendar file: one without an event is none (RFC 5545, 3.6). */
export const hasPlannerCalendar = (planner: Pick<Planner, 'units'>): boolean =>
  datedUnits(planner).length > 0;

/**
 * The units that have a day as an iCalendar file made at `now`: whole days, which leave the
 * learner free. A unit is the same event (`UID`) in every file, so that a calendar given a
 * later one moves what it has in place of adding it twice.
 */
export function plannerCalendar(
  planner: Planner,
  hrefOf: (unitId: string) => string,
  now: number,
): string {
  const about = (unit: ScheduledUnit): string => {
    const [chapter, length] = [planner.chapterOf(unit), lengthText(unit, planner.pace)];
    return [
      planner.title || m.course_untitled(),
      chapter && m.course_plan_export_chapter({ title: chapter }),
      length && m.course_plan_export_length({ length }),
    ]
      .filter(Boolean)
      .join('\n');
  };
  const events = datedUnits(planner).map(({ unit, date }) => ({
    uid: `unit-${unit.unitId}@fvoci`,
    title: unit.title || m.course_unit_untitled(),
    when: { from: { date } },
    url: hrefOf(unit.unitId),
    about: about(unit),
    isFree: true,
  }));
  return icsCalendar(plannerTitle(planner), events, now);
}

/** The planner as Markdown: a checklist a day, the exams on theirs, the units without a day last. */
export function plannerMarkdown(planner: Planner): string {
  const { units, exams, pace, locale, today } = planner;
  const text = (words: string): string => markdownText(words, ' ');
  const examLine = ({ title, days }: ExamDay): string => `- **${dDayLabel(days)}** ${text(title)}`;
  const days = roadmapDays(units, exams, { filter: 'all', completed: true, today });
  const sections = days.map((day) => {
    const load = studyLoad(day.units, pace);
    const time = load.timed > 0 && runtimeText(load, pace);
    const heading = [
      day.date === null ? m.course_plan_filter_unscheduled() : dayWithWeekday(day.date, locale),
      load.lectures > 0 && m.course_plan_day_load({ count: load.lectures }),
      // The time of some of them is told as theirs, not as the day's (as in `ScheduleDayHead`).
      time &&
        (load.timed === load.lectures
          ? time
          : m.course_plan_day_timed({ count: load.timed, time })),
    ].filter(Boolean);
    const lines = day.units.map((unit) => {
      const [chapter, length] = [planner.chapterOf(unit), lengthText(unit, pace)];
      const name = [chapter, unit.title || m.course_unit_untitled()].filter(Boolean).map(text);
      return `- [${unit.completed ? 'x' : ' '}] ${name.join(' / ')}${length && ` · ${length}`}`;
    });
    return [`## ${heading.join(' · ')}`, '', ...day.exams.map(examLine), ...lines].join('\n');
  });
  const ahead = exams.map((exam) => `${examLine(exam)} · ${dayWithWeekday(exam.date, locale)}`);
  const head = [`# ${text(plannerTitle(planner))}`, ahead.join('\n')];
  return `${[...head, ...sections].filter((part) => part !== '').join('\n\n')}\n`;
}
