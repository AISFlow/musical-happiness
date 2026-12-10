/**
 * The paper a citation's preview asked the library to open
 * (CitationPreviewHost.svelte), taken once by the library's screen as it opens
 * (LibraryScreen.svelte): the library's address names no paper.
 */

/** A paper of the library, as its owner keeps it. */
export interface PaperRef {
  readonly ownerId: string;
  readonly libraryId: string;
  readonly itemKey: string;
}

let requested: { readonly workspaceId: string; readonly paper: PaperRef } | undefined;

/** Asks the library of `workspaceId` to open `paper` when it opens next. */
export function requestPaper(workspaceId: string, paper: PaperRef): void {
  requested = { workspaceId, paper };
}

/** The paper asked for in `workspaceId`, once: asked of another workspace, none. */
export function takeRequestedPaper(workspaceId: string): PaperRef | undefined {
  const asked = requested;
  requested = undefined;
  return asked?.workspaceId === workspaceId ? asked.paper : undefined;
}
