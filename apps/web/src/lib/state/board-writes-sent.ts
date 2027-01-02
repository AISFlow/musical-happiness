/**
 * The writes of a board, its cards and its views as they are sent (`board-writes.ts`).
 *
 * A write whose answer was lost (no answer came: status 0) may have been
 * stored all the same. Before it is taken for refused (its step leaves the
 * history, the screen takes it back), the thing is read again: when what is
 * stored already says everything the write said, the write was stored, and
 * that reading is its answer. A refusal the server answered is a refusal.
 * What is stored may say the same because somebody else wrote the same
 * meanwhile, and a value a later change replaced cannot be told apart: the
 * write is then taken for stored, and its undo writes back a value the
 * reader did make. A completion of a card that advances its own due date is
 * stored as the card's next occurrence, not done again: a newer version of
 * the card, due on the date its rule gives next and on the chain the
 * completion hands on, holds it (`storedAsAdvance`).
 */
import type { BlockPatch, BoardView, Container, ContainerPatch } from '../logic/wire.ts';

import {
  containerOnly,
  isBackendError,
  type CardPatch,
  type CardSummary,
  type CardTelling,
} from './backend.ts';
import type { BoardStore } from './board.svelte.ts';
import { reckoningOf, storedAsAdvance } from './card-advances.ts';
import { InverseValues, sameValue } from './inverse-values.ts';

/** The values of a board's or a card's patch: properties by key, definitions by identifier. */
export const propertyValues = new InverseValues('updatedProperties', 'deletedProperties');
const viewValues = new InverseValues('updatedFields', 'deletedFields');

/** A thing as the values a patch of it names (`InverseValues`). */
type AsPatch<T> = (thing: T) => Record<string, unknown>;

/**
 * `send`'s answer, or, when it was lost, what `read` finds if it holds the
 * write: every value of `patch` that is still the write's on the screen
 * (`own`: no later change replaced it, whatever value that change shows)
 * is stored. A value a later change replaced is not asked for: that change
 * may have been stored over it before the reading. What `held` says holds the
 * write is its answer whatever its values.
 */
async function answeredOrStored<T>(
  patch: object,
  values: InverseValues,
  as: AsPatch<T>,
  ways: {
    send: () => Promise<T>;
    read: () => Promise<T | undefined>;
    own: (key: string) => boolean;
    held?: (stored: T) => boolean;
  },
): Promise<T> {
  try {
    return await ways.send();
  } catch (error) {
    if (!isBackendError(error) || error.status !== 0) throw error;
    // dropped: unread, the write's own error is thrown on the next line
    const stored = await ways.read().catch(() => undefined);
    if (stored === undefined) throw error;
    if (ways.held?.(stored)) return stored;
    const storedValues = values.read(as(stored));
    for (const [key, value] of values.read(patch as Record<string, unknown>)) {
      if (ways.own(key) && !sameValue(storedValues.get(key), value)) {
        throw error;
      }
    }
    return stored;
  }
}

export function patchBoardOrStored(
  store: BoardStore,
  patch: ContainerPatch,
  own: (key: string) => boolean,
): Promise<Container> {
  const { backend } = store.workspace;
  return answeredOrStored(
    patch,
    propertyValues,
    (board: Container) => ({
      ...board,
      updatedProperties: board.properties,
      updatedCardProperties: board.cardProperties,
    }),
    {
      send: () => backend.patchContainer(store.boardId, patch),
      read: () => backend.container(store.boardId).then(containerOnly),
      own,
    },
  );
}

export function patchCardOrStored(
  store: BoardStore,
  cardId: string,
  patch: CardPatch,
  own: (key: string) => boolean,
  telling?: CardTelling,
): Promise<CardSummary> {
  const { backend } = store.workspace;
  // As shown when sent: the write's values on the card as the server last sent it.
  const before = store.card(cardId);
  return answeredOrStored(
    patch,
    propertyValues,
    (card: CardSummary) => ({
      parentId: card.parentId,
      title: card.title,
      icon: card.fields.icon,
      recurrence: card.fields.recurrence ?? null,
      updatedProperties: card.fields.properties,
    }),
    {
      send: () => backend.patchCard(store.boardId, cardId, patch, telling),
      read: async () => {
        // Its reactions are the open card's, read with it there.
        const {
          body: _body,
          reactions: _reactions,
          ...card
        } = await backend.card(store.boardId, cardId);
        return card;
      },
      own,
      held: (card) =>
        storedAsAdvance(store.board, before, card, patch, reckoningOf(store.workspace.settings)),
    },
  );
}

export function patchViewOrStored(
  store: BoardStore,
  viewId: string,
  patch: BlockPatch,
  own: (key: string) => boolean,
): Promise<BoardView> {
  const { backend } = store.workspace;
  return answeredOrStored(
    patch,
    viewValues,
    (view: BoardView) => ({ title: view.title, updatedFields: view.fields }),
    {
      send: () => backend.patchView(store.boardId, viewId, patch),
      read: async () => (await backend.views(store.boardId)).find((view) => view.id === viewId),
      own,
    },
  );
}
