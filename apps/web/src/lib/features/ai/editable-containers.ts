/**
 * The boards or wikis of a workspace the reader may write in, for what the assistant drew
 * up to be put in. The kinds are named here and a diary is none of them: it is never
 * offered. The containers the sidebar lists do not say what the reader may do in them, so
 * the server is asked of each, a few at a time.
 */
import type { Container } from '$lib/logic/wire.ts';
import { isBackendError } from '$lib/state/problems.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

export type DraftPlaceKind = 'board' | 'wiki';

/** How many containers are asked about at once. */
const AT_ONCE = 6;

export async function editableContainers(
  workspace: Workspace,
  kind: DraftPlaceKind,
): Promise<Container[]> {
  const listed = workspace.containers.filter(
    (container) => container.kind === kind && !container.isTemplate && !container.isBuiltin,
  );
  const editable = new Set<string>();
  const waiting = [...listed];
  const askInTurn = async (): Promise<void> => {
    for (let next = waiting.shift(); next; next = waiting.shift()) {
      if (await mayEdit(workspace, next.id)) editable.add(next.id);
    }
  };
  await Promise.all(Array.from({ length: AT_ONCE }, askInTurn));
  return listed.filter((container) => editable.has(container.id));
}

async function mayEdit(workspace: Workspace, containerId: string): Promise<boolean> {
  try {
    return (await workspace.backend.myPermissions(containerId)).canEdit;
  } catch (error) {
    // Gone, or no longer the reader's: it is not one to write in. Anything else is no answer.
    if (isBackendError(error) && (error.status === 403 || error.status === 404)) return false;
    throw error;
  }
}
