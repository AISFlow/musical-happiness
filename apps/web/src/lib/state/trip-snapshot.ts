/**
 * What a change of a trip makes of its snapshot, shown before the server has answered
 * (`TripStore`): each gives a new snapshot, or part of one, and leaves the old as it was.
 */
import type {
  TripListName,
  TripLists,
  TripNote,
  TripSettings,
  TripSettingsUpdate,
  TripSnapshot,
} from './trip-types.ts';

/** Inserts `made` into `notes` right after `after` (or first if `""`, else last). */
export function insertNote(
  notes: readonly TripNote[],
  made: TripNote,
  after: string | null | undefined,
): TripNote[] {
  if (after === '') return [made, ...notes];
  if (after) {
    const at = notes.findIndex((note) => note.id === after);
    if (at >= 0) return [...notes.slice(0, at + 1), made, ...notes.slice(at + 1)];
  }
  return [...notes, made];
}

/** The settings once `update` is saved: clearable fields (`startDate`, `endDate`, `budgetHomeMinor`) clear on `null`/`""`. */
export function settingsAfter(settings: TripSettings, update: TripSettingsUpdate): TripSettings {
  const next: Record<string, unknown> = { ...settings };
  for (const [key, value] of Object.entries(update)) {
    if (value === undefined) continue;
    if (value === null) {
      if (key === 'startDate' || key === 'endDate' || key === 'budgetHomeMinor') {
        next[key] = null;
      }
      continue;
    }
    if ((key === 'startDate' || key === 'endDate') && value === '') {
      next[key] = null;
      continue;
    }
    next[key] = value;
  }
  return next as unknown as TripSettings;
}

/** The fields of a patch that it sets (absent ones and `null`s of fields kept are left out). */
export function defined<T extends object>(patch: T): Partial<T> {
  return Object.fromEntries(Object.entries(patch).filter(([, v]) => v !== undefined)) as Partial<T>;
}

const SNAPSHOT_LISTS = {
  travelers: 'travelers',
  expenses: 'expenses',
} as const satisfies Record<TripListName, keyof TripSnapshot>;

/** The snapshot with the row `id` of `list` changed (or gone, for `undefined`). */
export function withRow<L extends TripListName>(
  snapshot: TripSnapshot,
  list: L,
  id: string,
  change: (row: TripLists[L]['row']) => TripLists[L]['row'] | undefined,
): TripSnapshot {
  const key = SNAPSHOT_LISTS[list];
  const rows = snapshot[key] as TripLists[L]['row'][];
  const next = rows.flatMap((row) => (row.id === id ? (change(row) ?? []) : [row]));
  return { ...snapshot, [key]: next };
}
