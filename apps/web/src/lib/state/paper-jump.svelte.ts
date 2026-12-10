/**
 * A paper the search chose, for the library to open: the search goes to the
 * library's address and leaves the paper here, and the library of that
 * workspace, as it is shown or already was, takes it once and opens it at its
 * page. A paper left for another workspace is dropped when one is taken, and
 * one left longer ago than the library takes to be shown is no more: its
 * reader went elsewhere before the library came, and a library they open
 * later opens no paper they did not choose then.
 */
import type { PaperPlace } from '$lib/state/content-search.ts';
import type { SelectedPaperRef } from '$lib/state/library.svelte.ts';

export interface PaperJump {
  readonly workspaceId: string;
  readonly ref: SelectedPaperRef;
  /** 1-based. */
  readonly page: number;
}

/** How long a jump waits for its library: longer than the library's code takes to load. */
const JUMP_WAITS_MS = 10_000;

let wanted = $state.raw<{ readonly jump: PaperJump; readonly until: number } | undefined>(
  undefined,
);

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
  wanted = { jump, until: Date.now() + JUMP_WAITS_MS };
}

/** The paper left for the library of `workspaceId`, once; none after it was taken. */
export function takePaperJump(workspaceId: string): PaperJump | undefined {
  const left = wanted;
  if (left === undefined) return undefined;
  wanted = undefined;
  if (Date.now() > left.until) return undefined;
  return left.jump.workspaceId === workspaceId ? left.jump : undefined;
}
