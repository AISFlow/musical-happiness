/** Where the reader of an article is, and where they may go on to from it. */
import { isOwnSpace } from '$lib/state/workspace-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** The page or the entry made of an article, as the address names it. */
export type SentPlace =
  | { readonly workspaceId: string; readonly wikiId: string; readonly pageId: string }
  | { readonly workspaceId: string; readonly journalId: string; readonly entryId: string };

/** Whether the workspace the article is of is still the one open, and one shared with others. */
export function stillIn(workspace: Workspace, workspaceId: string): boolean {
  const { entered, info } = workspace;
  return entered === 'ready' && info?.id === workspaceId && !isOwnSpace(info);
}
