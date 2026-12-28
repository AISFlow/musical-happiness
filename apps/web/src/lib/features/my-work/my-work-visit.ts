/**
 * Who asked for something on the page of their work, and in which workspace: what is answered
 * later (code that is fetched, names that are read) is for them alone, there, while it is open.
 */
import { isOpen } from '$lib/state/workspace-entry.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

export interface WorkVisit {
  readonly workspaceId: string;
  readonly account: string;
}

/** The visit now; none where nobody is signed in, or the space is not open to them. */
export function visitOf({ info, me }: Workspace): WorkVisit | undefined {
  return info && me && isOpen(info) ? { workspaceId: info.id, account: me.id } : undefined;
}

/** Whether `visit` is the one now. */
export function isStill(workspace: Workspace, visit: WorkVisit | undefined): visit is WorkVisit {
  const now = visitOf(workspace);
  return (
    now !== undefined && now.workspaceId === visit?.workspaceId && now.account === visit.account
  );
}
