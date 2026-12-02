/**
 * Undo-wrapped card, view, and board mutation helpers for `BoardStore`
 * (`board.svelte.ts`), extracted to keep `BoardStore` well within 500 lines.
 */
import type { BoardView, Card, Container } from '../logic/wire.ts';

import type { CardDraft, CardPatch, CardSummary, ViewDraft } from './backend.ts';
import { deleteCardForUndo, deleteViewForUndo, performBoardAction } from './board-sync.ts';
import type { BoardWrites, BlockWrites } from './board-writes.ts';
import type { BoardStore } from './board.svelte.ts';
import {
  cardPatches,
  containerPatches,
  isEmptyBlockPatch,
  isEmptyCardPatch,
  isEmptyContainerPatch,
  viewPatches,
} from './patches.ts';
import { advancedFrom, completesAdvancing, propertiesOf, undoOfAdvance } from './card-advances.ts';
import { revertCardsForUndo, takingBack } from './card-reverts.ts';
import { nextCardNotices, nextMadeBy, type MadeNext } from './next-cards.svelte.ts';
import { authorIds } from './user-names.ts';
import { reread, take } from './write.ts';

export async function changeBoardCard(
  store: BoardStore,
  cardWrites: BlockWrites<CardSummary, ReturnType<typeof cardPatches>[0]>,
  cardId: string,
  change: (card: CardSummary) => Card,
  description = 'changeCard',
  groupId?: string,
): Promise<void> {
  const current = store.card(cardId);
  if (!current) return;
  const target = change(current);
  const [forward, backward] = cardPatches(target, current);
  if (isEmptyCardPatch(forward)) return;
  const completing = completesAdvancing(store.board, current, target);
  let said = false;
  /** The next card the last redo made (completing a card that repeats): its undo takes it back. */
  let made: MadeNext | undefined;
  /** The due date the last redo advanced the card from, in place: its undo gives it back. */
  let advanced: ReturnType<typeof advancedFrom>;
  const performing = performBoardAction(
    store,
    async () => {
      // A completion that advances the card goes as the card is read when it is sent, a
      // redo's as the undo left it: one of the same occurrence from elsewhere refuses it.
      const sending = completing ? await asReadNow(store, cardWrites, cardId, forward) : forward;
      const before = store.card(cardId) ?? current;
      await cardWrites.write(cardId, sending, backward, said);
      const after = store.card(cardId);
      made = nextMadeBy(current, after);
      advanced = completing
        ? advancedFrom(store.board, before, after, propertiesOf(forward))
        : undefined;
      said = true;
    },
    async () => {
      if (advanced) {
        await cardWrites.write(cardId, undoOfAdvance(backward, advanced), forward, true);
        return;
      }
      if (!made) {
        await cardWrites.write(cardId, backward, forward, true);
        return;
      }
      // The values and the next card go back together: the card repeats again
      // once its next card is gone, all in one write.
      const { updatedProperties, deletedProperties, ...rest } = backward;
      await revertCardsForUndo(store, [
        {
          cardId,
          ...(updatedProperties ? { updatedProperties } : {}),
          ...(deletedProperties ? { deletedProperties } : {}),
          ...takingBack(made),
        },
      ]);
      if (!isEmptyCardPatch(rest)) await cardWrites.write(cardId, rest, forward, true);
    },
    description,
    groupId,
    cardWrites.keep(cardId, backward),
  );
  // The step is in place as soon as it is performed.
  const step = store.workspace.undo.currentStep;
  await performing;
  if (made) nextCardNotices(store.workspace).say([made], step);
}

/** `patch` as the card is read once the writes of it under way are answered (`readAt`). */
async function asReadNow(
  store: BoardStore,
  cardWrites: BlockWrites<CardSummary, CardPatch>,
  cardId: string,
  patch: CardPatch,
): Promise<CardPatch> {
  await cardWrites.settled(cardId);
  const read = store.card(cardId);
  return read ? { ...patch, readAt: read.updatedAt } : patch;
}

export function createBoardCard(
  store: BoardStore,
  draft: CardDraft,
  groupId?: string,
): Promise<CardSummary | undefined> {
  let made = false;
  return performBoardAction(
    store,
    async () => {
      const card = await store.workspace.backend.createCard(
        store.boardId,
        made ? { ...draft, quiet: true } : draft,
      );
      made = true;
      void store.workspace.learnUsers(authorIds([card]));
      store.cards = take(store.cards, card);
      return card;
    },
    async (card) => {
      await deleteCardForUndo(store, card.id);
      store.cards = store.cards.filter((existing) => existing.id !== card.id);
    },
    'createCard',
    groupId,
  );
}

export async function duplicateBoardCard(
  store: BoardStore,
  cardId: string,
  asTemplate?: boolean,
): Promise<CardSummary | undefined> {
  const isUndoBusy = (): boolean => store.workspace.undo.busy;
  const wasBusy = isUndoBusy();
  const copy = await performBoardAction(
    store,
    async () => {
      const card = await store.workspace.backend.duplicateCard(store.boardId, cardId, asTemplate);
      void store.workspace.learnUsers(authorIds([card]));
      store.cards = take(store.cards, card);
      return card;
    },
    async (card) => {
      await deleteCardForUndo(store, card.id);
      store.cards = store.cards.filter((existing) => existing.id !== card.id);
    },
    'duplicateCard',
  );
  return !wasBusy && isUndoBusy() ? undefined : copy;
}

export async function changeBoardView(
  store: BoardStore,
  viewWrites: BlockWrites<BoardView, ReturnType<typeof viewPatches>[0]>,
  viewId: string,
  change: (view: BoardView) => BoardView,
  description = 'changeView',
  groupId?: string,
): Promise<void> {
  const current = store.view(viewId);
  if (!current) return;
  const [forward, backward] = viewPatches(change(current), current);
  if (isEmptyBlockPatch(forward)) return;
  await performBoardAction(
    store,
    () => viewWrites.write(viewId, forward, backward),
    () => viewWrites.write(viewId, backward, forward),
    description,
    groupId,
    viewWrites.keep(viewId, backward),
  );
}

export async function rereadBoardViews(
  store: BoardStore,
  viewWrites: BlockWrites<BoardView, ReturnType<typeof viewPatches>[0]>,
  isInactive: () => boolean,
  waitForId?: string,
): Promise<void> {
  if (waitForId !== undefined) await viewWrites.settled(waitForId);
  const before = store.views.map((view) => view.id);
  const views = await store.workspace.backend.views(store.boardId);
  if (isInactive()) return;
  store.views = reread(store.views, views, before, (view) => viewWrites.receive(view));
}

export function createBoardView(
  store: BoardStore,
  draft: ViewDraft,
): Promise<BoardView | undefined> {
  return performBoardAction(
    store,
    async () => {
      const view = await store.workspace.backend.createView(store.boardId, draft);
      store.views = take(store.views, view);
      return view;
    },
    async (view) => {
      await deleteViewForUndo(store, view.id);
      store.views = store.views.filter((existing) => existing.id !== view.id);
    },
    'createView',
  );
}

export async function deleteBoardView(store: BoardStore, viewId: string): Promise<void> {
  const gone = store.view(viewId);
  if (!gone) return;
  await performBoardAction(
    store,
    async () => {
      store.deleting(viewId);
      await store.workspace.backend.deleteView(store.boardId, viewId);
      store.views = store.views.filter((view) => view.id !== viewId);
    },
    async () => {
      await store.workspace.backend.restoreView(store.boardId, viewId);
      store.views = take(store.views, gone);
    },
    'deleteView',
  );
}

export async function changeBoardContainer(
  store: BoardStore,
  boardWrites: BoardWrites,
  change: (board: Container) => Container,
  description = 'changeBoard',
  groupId?: string,
): Promise<void> {
  if (!store.board) return;
  const [forward, backward] = containerPatches(change(store.board), store.board);
  if (isEmptyContainerPatch(forward)) return;
  await performBoardAction(
    store,
    () => boardWrites.write(forward, backward),
    () => boardWrites.write(backward, forward),
    description,
    groupId,
    boardWrites.keep(backward),
  );
}
