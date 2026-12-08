/**
 * Creating a new journal container lazily from the new-container dialog,
 * mirroring `trip-create.ts` so the shell carries zero journal code until needed.
 */
import type { Container } from '../logic/wire.ts';

import type { ContainerDraft } from './new-container.ts';
import type { Workspace } from './workspace.svelte.ts';

export async function newJournal(
  workspace: Workspace,
  draft: ContainerDraft,
  into: Workspace['info'],
): Promise<Container | undefined> {
  const shown = into;
  const loader = workspace.backend.journals;
  if (!shown || !loader) return undefined;
  try {
    const api = await loader();
    const made = await api.createJournal(shown.id, {
      title: draft.title,
      visibility: draft.visibility,
    });
    if (workspace.info?.id === shown.id) workspace.receiveContainer(made);
    return made;
  } catch (error) {
    workspace.report('save', error);
    return undefined;
  }
}
