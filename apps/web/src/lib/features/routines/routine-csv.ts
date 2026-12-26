/**
 * The reader's own days as a CSV file, to look back on in a spreadsheet: a row for each day
 * logged, the first day first, of the year the page has read. Archived routines are not
 * among them: the page has none of their days.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { csvBlob, csvText } from '$lib/logic/csv.ts';
import type { ExportCell } from '$lib/logic/properties.ts';
import { isDone } from '$lib/logic/routine-days.ts';
import { fileName, saveBlob } from '$lib/save.ts';
import type { RoutineList } from '$lib/state/routine-types.ts';

/** Whether there is a day to save. */
export function logged(list: Pick<RoutineList, 'routines'>): boolean {
  return list.routines.some((routine) => routine.logs.length > 0);
}

/** The days as the text of the file; whether a day met its target is 1 or 0, to be summed. */
export function routineCsv(list: Pick<RoutineList, 'routines'>): string {
  const head: ExportCell[] = [
    m.routine_csv_date(),
    m.routine_team_pick(),
    m.routine_field_value(),
    m.routine_field_unit(),
    m.routine_field_target(),
    m.routine_csv_done(),
    m.routine_field_note(),
  ];
  const days = list.routines
    .flatMap((routine) => routine.logs.map((log) => ({ routine, log })))
    .sort((a, b) => a.log.date.localeCompare(b.log.date));
  const rows = days.map(({ routine, log }): ExportCell[] => [
    log.date,
    routine.title,
    log.value,
    routine.unit,
    routine.targetValue,
    isDone(routine.kind, routine.targetValue, log.value) ? 1 : 0,
    log.note,
  ]);
  return csvText([head, ...rows]);
}

/** Saves the days as a file named by the first and the last day it is of. */
export function saveRoutineCsv(list: RoutineList): void {
  const name = fileName(`${m.routine_title()} ${list.from} – ${list.to}`, '.csv', 'routines');
  saveBlob(csvBlob(routineCsv(list)), name);
}
