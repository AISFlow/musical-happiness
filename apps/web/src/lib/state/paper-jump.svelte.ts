/**
 * A paper the search chose, for the library to open: the search goes to the
 * library's address and leaves the paper here, and the library of that
 * workspace, as it is shown or already was, takes it once and opens it at its
 * page. A paper left for another workspace is dropped when one is taken.
 */
import type { PaperPlace } from '$lib/state/content-search.ts';
import type { SelectedPaperRef } from '$lib/state/library.svelte.ts';

export interface PaperJump {
  readonly workspaceId: string;
  readonly ref: SelectedPaperRef;
  /** 1-based. */
  readonly page: number;
}

let wanted = $state.raw<PaperJump | undefined>(undefined);

/** How the library opens the paper at `place`: by its item where it is one, else by its file. */
export function refOfPaper(place: PaperPlace, title: string): SelectedPaperRef | undefined {
  const { ownerId, libraryId, itemKey, davNodeId } = place;
  if (ownerId && libraryId && itemKey) {
    return { kind: 'item', ownerId, libraryId, itemKey, davNodeId };
  }
  return davNodeId ? { kind: 'file', davNodeId, title } : undefined;
}

/** Leaves `jump` for the library of its workspace to open. */
export function leavePaperJump(jump: PaperJump): void {
  wanted = jump;
}

/** The paper left for the library of `workspaceId`, once; none after it was taken. */
export function takePaperJump(workspaceId: string): PaperJump | undefined {
  const jump = wanted;
  if (jump === undefined) return undefined;
  wanted = undefined;
  return jump.workspaceId === workspaceId ? jump : undefined;
}
