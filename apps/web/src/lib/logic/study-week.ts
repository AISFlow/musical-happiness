/**
 * The seven days of a course's schedule from today on: how many lectures each has and how long
 * they take at the learner's pace, whether it is a day to study at all, and the exams on it.
 */
import { studyDaysIncludes } from './course-schedule.ts';
import { addDays, type CalendarDate } from './dates.ts';
import {
  studyLoad,
  type ExamDay,
  type LecturePace,
  type PlannedUnit,
  type StudyLoad,
} from './lecture-pacing.ts';

const WEEK = [0, 1, 2, 3, 4, 5, 6] as const;

export interface StudyDay {
  readonly date: CalendarDate;
  /** Of every lecture on the day, done or not, as the day's own heading tells it. */
  readonly load: StudyLoad;
  /** Not one of the course's study days. */
  readonly isRest: boolean;
  readonly exams: readonly ExamDay[];
}

export interface WeekFrom {
  readonly today: CalendarDate;
  readonly pace: LecturePace;
  /** The course's study days (`CourseSchedule.studyDays`); undefined where it has not said. */
  readonly studyDays: number | undefined;
}

export function studyWeek(
  units: readonly Pick<PlannedUnit, 'amount' | 'amountUnit' | 'effectiveDate'>[],
  exams: readonly ExamDay[],
  { today, pace, studyDays }: WeekFrom,
): StudyDay[] {
  return WEEK.map((offset) => {
    const date = addDays(today, offset);
    return {
      date,
      load: studyLoad(
        units.filter((unit) => unit.effectiveDate === date),
        pace,
      ),
      isRest: studyDays !== undefined && !studyDaysIncludes(studyDays, date),
      exams: exams.filter((exam) => exam.date === date),
    };
  });
}
