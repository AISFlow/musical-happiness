import type { CardStore } from './card.svelte.ts';
import { CommentThreadStore } from './comment-thread.svelte.ts';

/** The comments of a card: read and written on its board, by who may there. */
export function commentThreadOf(card: CardStore): CommentThreadStore {
  const { board, cardId } = card;
  const { workspace, boardId } = board;
  return new CommentThreadStore({
    workspace,
    parentId: cardId,
    containerId: boardId,
    joined: (write) => board.writeJoined(write),
    role: () => board.role,
    permissions: () => board.effectivePermissions,
    joinable: () => board.joinable,
    onDeleting: (commentId) => {
      board.deleting(commentId, cardId);
    },
    onConflict: () => card.refresh(),
    api: {
      list: () => workspace.backend.comments(boardId, cardId),
      create: (body) =>
        board.writeJoined(() => workspace.backend.createComment(boardId, cardId, body)),
      patch: (commentId, write) =>
        board.writeJoined(() => workspace.backend.patchComment(boardId, commentId, write, cardId)),
      remove: (commentId) =>
        board.writeJoined(() => workspace.backend.deleteComment(boardId, cardId, commentId)),
      restore: (commentId) =>
        board.writeJoined(() => workspace.backend.restoreComment(boardId, cardId, commentId)),
      versions: (commentId) => workspace.backend.commentVersions(boardId, commentId, cardId),
    },
  });
}
