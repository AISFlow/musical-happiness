/**
 * Making a trip from the window of new things: an empty one, or one read from
 * an `.xlsx` workbook. Fetched only when a trip is made, so that the shell
 * carries nothing of trips.
 */
import type { Container } from '../logic/wire.ts';

import type { ContainerDraft } from './new-container.ts';
import type { TripImportCounts } from './trip-types.ts';
import type { Workspace } from './workspace.svelte.ts';

/**
 * What reading a workbook into a new trip told (how many of each it read, and
 * what it left out), kept from the making of the trip until its page shows it.
 */
export interface TripImportNote {
  readonly counts: TripImportCounts;
  readonly warnings: readonly string[];
}

const notes = new Map<string, TripImportNote>();

/** The note of the trip just made by an import, once: opened again, the trip is just the trip. */
export function takeImportNote(tripId: string): TripImportNote | undefined {
  const note = notes.get(tripId);
  notes.delete(tripId);
  return note;
}

/** Makes the trip in the workspace shown and puts it in the sidebar; undefined where refused (told). */
export async function newTrip(
  workspace: Workspace,
  draft: ContainerDraft,
): Promise<Container | undefined> {
  const shown = workspace.info;
  const trips = workspace.backend.trips;
  if (!shown || !trips) return undefined;
  try {
    const api = await trips();
    let made: Container;
    if (draft.file) {
      // What the sheet gave and what it left out are told on the trip's page.
      const { container, counts, warnings } = await api.importXlsx(
        shown.id,
        draft.file,
        draft.title,
      );
      made = container;
      notes.set(made.id, { counts, warnings });
    } else {
      made = await api.createTrip(shown.id, {
        title: draft.title,
        visibility: draft.visibility,
        icon: '✈️',
      });
    }
    workspace.receiveContainer(made);
    return made;
  } catch (error) {
    workspace.report('save', error);
    return undefined;
  }
}
