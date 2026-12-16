/**
 * Makes what the window of new things asked for in the workspace shown: a
 * board (with its first view and columns, or the review-and-response board of
 * the `academic-rnr` template), a wiki, a course, a diary or a trip. Captures
 * the destination workspace before any dynamic import so switching workspaces
 * while a chunk loads never writes into the newly entered workspace.
 */
import { loadModule } from '$lib/chunk-reload.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { Container } from '$lib/logic/wire.ts';
import type { ContainerDraft, NewKind } from '$lib/state/new-container.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

export async function makeNew(
  workspace: Workspace,
  kind: NewKind,
  draft: ContainerDraft,
): Promise<Container | undefined> {
  // The space is the one shown now, not when a lazy chunk finishes loading.
  const into = workspace.info;
  if (!into) return undefined;
  const privateMembers = draft.visibility === 'private' ? draft.members : undefined;
  const reportLoad = (error: unknown): void => {
    workspace.report('load', error);
  };
  switch (kind) {
    case 'board': {
      if (draft.template === 'academic-rnr') {
        const mod = await loadModule(() => import('$lib/state/rnr-board.ts'), reportLoad);
        return mod?.newRnrBoard(workspace, { ...draft, members: privateMembers }, into);
      }
      return workspace.createBoard(
        { ...draft, members: privateMembers, scaffold: true },
        m['View.NewBoardTitle'](),
        m.shell_new_board_status(),
      );
    }
    case 'wiki': {
      const mod = await loadModule(() => import('$lib/state/wiki-parts.ts'), reportLoad);
      return mod?.createWiki(workspace, { ...draft, members: privateMembers }, into);
    }
    case 'journal': {
      const mod = await loadModule(() => import('$lib/state/journal-create.ts'), reportLoad);
      return mod?.newJournal(workspace, draft, into);
    }
    case 'course': {
      const mod = await loadModule(() => import('$lib/state/course-parts.ts'), reportLoad);
      return mod?.createCourse(workspace, { ...draft, minimumRole: 'commenter' }, into);
    }
    case 'diary': {
      const mod = await loadModule(() => import('$lib/state/diary.svelte.ts'), reportLoad);
      return mod?.newDiary(workspace, draft.title, into);
    }
    case 'trip': {
      const mod = await loadModule(() => import('$lib/state/trip-create.ts'), reportLoad);
      return mod?.newTrip(workspace, draft, into);
    }
  }
}
