/** What is done to the files attached to a card: one goes up and is attached, one is taken out. */
import { isBackendError, type Attachment } from './backend.ts';
import type { CardStore } from './card.svelte.ts';
import { UploadKept } from './transfers-failure.ts';

/** Takes an attachment out of the card, as a step that can be undone. */
export async function deleteCardAttachment(card: CardStore, attachmentId: string): Promise<void> {
  const { board, cardId } = card;
  const { workspace, boardId } = board;
  const child = card.attachments.find((existing) => existing.id === attachmentId);
  try {
    await workspace.undo.perform(
      async () => {
        board.deleting(attachmentId);
        await board.writeJoined(() =>
          workspace.backend.deleteAttachment(boardId, cardId, attachmentId),
        );
        card.forget([attachmentId]);
      },
      async () => {
        await board.writeJoined(() =>
          workspace.backend.restoreAttachment(boardId, cardId, attachmentId),
        );
        if (child) card.receive(child);
      },
      'deleteAttachment',
    );
  } catch (error) {
    workspace.report('save', error);
  }
}

/** Attaches `file` to the card; where it is the reader's first write on an open board, once they have joined it. */
export async function attachToCard({ board, cardId }: CardStore, file: File): Promise<void> {
  const { workspace, boardId } = board;
  const { backend } = workspace;
  const shown = (attachment: Attachment): void => {
    const open = workspace.board?.openCard;
    if (open?.cardId === cardId && open.board.boardId === boardId) open.receive(attachment);
  };
  await workspace.transfers.upload({
    file,
    card: cardId,
    retryable: true,
    async send(options) {
      const uploaded = await board.writeJoined(() => backend.upload(boardId, file, options));
      options.signal.throwIfAborted();
      const attachment = await backend.createAttachment(boardId, cardId, uploaded);
      if (!options.signal.aborted) {
        shown(attachment);
        return;
      }
      try {
        await backend.deleteAttachment(boardId, cardId, attachment.id);
      } catch (error) {
        if (isBackendError(error) && error.status === 404) return;
        shown(attachment);
        throw new UploadKept(error);
      }
    },
  }).done;
}
