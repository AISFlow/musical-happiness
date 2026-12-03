/**
 * Makes what the window of new things asked for in the workspace shown: a
 * board (with its first view and columns), a wiki, a course, a diary or a
 * trip. The trip's code comes when one is first made.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { Container } from '$lib/logic/wire.ts';
import {
  createCourse,
  createWiki,
  newDiary,
  type ContainerDraft,
  type NewKind,
  type Workspace,
} from '$lib/state/index.ts';

export function makeNew(
  workspace: Workspace,
  kind: NewKind,
  draft: ContainerDraft,
): Promise<Container | undefined> {
  switch (kind) {
    case 'board':
      return workspace.createBoard(
        { ...draft, scaffold: true },
        m['View.NewBoardTitle'](),
        m.shell_new_board_status(),
      );
    case 'wiki':
      return createWiki(workspace, draft);
    case 'course':
      return createCourse(workspace, { ...draft, minimumRole: 'commenter' });
    case 'diary':
      return newDiary(workspace, draft.title);
    case 'trip': {
      // The space is the one shown now, not when the chunk has come.
      const into = workspace.info;
      return import('$lib/state/trip-create.ts').then(({ newTrip }) =>
        newTrip(workspace, draft, into),
      );
    }
  }
}
