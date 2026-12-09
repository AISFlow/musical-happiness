/**
 * Instantiates a card from a board card template, keeping the board's card list
 * updated and guarding against navigating away while the request is in flight.
 */
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { whileHere } from '$lib/state/here.ts';
import { take } from '$lib/state/write.ts';

export async function instantiateBoardCardTemplate(
  board: BoardStore,
  templateId: string,
  onOpened: (cardId: string) => void,
): Promise<void> {
  const { workspace } = board;
  const loader = workspace.backend.boardCardTemplates;
  const wsId = workspace.info?.id;
  if (!loader || !wsId || !board.board) return;
  try {
    const api = await loader();
    const card = await whileHere(board, () =>
      api.instantiate(wsId, board.boardId, templateId, {
        timeZone: workspace.regional.timeZone,
      }),
    );
    if (!card) return;
    board.cards = take(board.cards, card);
    onOpened(card.id);
  } catch (error) {
    workspace.report('save', error);
  }
}
