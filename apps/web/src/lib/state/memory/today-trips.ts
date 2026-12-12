/**
 * The trips of the hub of today in memory, as the server reads them: those
 * under way or starting within a week (`D-7` to their last day), with the note
 * of today and how much of their checklists is ticked.
 */
import { addDays, daysBetween, parseCalendarDate, type CalendarDate } from '../../logic/dates.ts';
import type { TodayTripItem, TodayWorkspaceMeta } from '../backend.ts';

import type { MemoryContainerContext } from './container-ops.ts';
import { notesOf } from './trip-notes.ts';

/** How many of a section the hub is given at most, as the server's `TODAY_SECTION_LIMIT`. */
const LIMIT = 100;

function daysUntil(today: CalendarDate, start: string | null | undefined): number {
  const day = start ? parseCalendarDate(start) : undefined;
  return day ? daysBetween(today, day) : 0;
}

export function memoryTodayTrips(
  ctx: MemoryContainerContext,
  workspaceId: string,
  meta: TodayWorkspaceMeta,
  today: string,
): { trips: TodayTripItem[]; hasMoreTrips: boolean } {
  const day = parseCalendarDate(today);
  if (!day) return { trips: [], hasMoreTrips: false };
  const soon = addDays(day, 7);
  const trips: TodayTripItem[] = [];
  for (const container of ctx.world.containers.values()) {
    if (container.workspaceId !== workspaceId || container.kind !== 'trip') continue;
    if (!(ctx.world.members.get(container.id) ?? []).some((one) => one.userId === ctx.userId))
      continue;
    const trip = ctx.world.trips.get(container.id);
    if (!trip) continue;
    const { startDate, endDate } = trip.settings;
    const notes = notesOf(ctx.world, container.id);
    const days = notes.filter((note) => note.sectionKind === 'day');
    const todayAt = days.findIndex((note) => note.dayDate === today);
    const todayNote = days[todayAt];
    const shown =
      startDate && endDate
        ? startDate <= soon && endDate >= today
        : startDate
          ? startDate <= soon && startDate >= today
          : endDate
            ? endDate >= today
            : todayNote !== undefined;
    if (!shown) continue;
    trips.push({
      workspace: meta,
      containerId: container.id,
      tripTitle: container.title,
      tripIcon: container.icon ?? '',
      startDate: startDate ?? '',
      endDate: endDate ?? '',
      daysUntilStart: daysUntil(day, startDate),
      tasksDone: notes.reduce((sum, note) => sum + note.tasksDone, 0),
      tasksTotal: notes.reduce((sum, note) => sum + note.tasksTotal, 0),
      ...(todayNote
        ? {
            todayNote: {
              noteId: todayNote.id,
              title: todayNote.title,
              place: todayAt + 1,
              tasksDone: todayNote.tasksDone,
              tasksTotal: todayNote.tasksTotal,
            },
          }
        : {}),
    });
  }
  trips.sort(
    (a, b) => a.daysUntilStart - b.daysUntilStart || a.containerId.localeCompare(b.containerId),
  );
  return { trips: trips.slice(0, LIMIT), hasMoreTrips: trips.length > LIMIT };
}
