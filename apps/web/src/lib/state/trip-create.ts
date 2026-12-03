/**
 * Making a trip from the window of new things: an empty one, or one read from
 * an `.xlsx` workbook. Fetched only when a trip is made, so that the shell
 * carries nothing of trips.
 */
import type { Container } from '../logic/wire.ts';

import type { ContainerDraft } from './new-container.ts';
import type { Workspace } from './workspace.svelte.ts';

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
    const made = draft.file
      ? (await api.importXlsx(shown.id, draft.file, draft.title)).container
      : await api.createTrip(shown.id, {
          title: draft.title,
          visibility: draft.visibility,
          icon: '✈️',
        });
    workspace.receiveContainer(made);
    return made;
  } catch (error) {
    workspace.report('save', error);
    return undefined;
  }
}
