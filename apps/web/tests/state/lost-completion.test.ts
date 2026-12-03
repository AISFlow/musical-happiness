/**
 * A completion whose answer was lost (status 0) is read again: one of a card that
 * advances its own due date (`advance_due`) is stored as the card's next occurrence,
 * not done again, and is taken for stored all the same, single or with others, so
 * that its undo step stays and gives the due date before back. A card that makes its
 * next card instead (`spawn_next`) stays done, as the write said.
 */
import { describe, expect, it, vi } from 'vitest';

import type { Recurrence } from '$lib/logic/recurrence.ts';
import { cardProperty } from '$lib/logic/wire.ts';
import { BackendError, setCardsProperty, type BoardStore } from '$lib/state/index.ts';

import { settle, setup, STATUS } from './support.ts';

const DUE = 'due';
const HOWS = ['single', 'bulk'] as const;

/** The small board with a due date it names and `done` as its rule of done, open. */
async function chores() {
  const made = setup();
  const found = [...made.world.containers.values()].find((board) => board.title === 'Small');
  if (!found) throw new Error('the seed has no such board');
  await made.backend.patchContainer(found.id, {
    updatedCardProperties: [{ id: DUE, name: 'Due', type: 'date', options: [] }],
    doneWhen: { kind: 'option', propertyId: STATUS, optionIds: ['done'] },
    dueDatePropertyId: DUE,
  });
  await made.workspace.load();
  const board = await made.workspace.openBoard(found.id);
  const read = (cardId: string) => made.backend.card(found.id, cardId);
  return { ...made, board, read };
}

/** Completes `cardId` as `how` says, its write stored and its answer lost. */
async function completeLosingAnswer(
  board: BoardStore,
  cardId: string,
  how: (typeof HOWS)[number],
): Promise<void> {
  const { backend } = board.workspace;
  if (how === 'single') {
    const patch = backend.patchCard.bind(backend);
    vi.spyOn(backend, 'patchCard').mockImplementationOnce(async (...args) => {
      await patch(...args);
      throw new BackendError(0);
    });
    await board.setCardProperty(cardId, STATUS, 'done');
  } else {
    const batch = backend.batchPatchCards.bind(backend);
    vi.spyOn(backend, 'batchPatchCards').mockImplementationOnce(async (...args) => {
      await batch(...args);
      throw new BackendError(0);
    });
    await setCardsProperty(board, [cardId], STATUS, 'done');
  }
  await settle();
}

describe('a completion whose answer was lost', () => {
  for (const how of HOWS) {
    it(`is stored when it advanced the card in place, and its undo stays (${how})`, async () => {
      const { board, workspace, read } = await chores();
      const monthly: Recurrence = { every: 1, unit: 'month', anchor: 'due', mode: 'advance_due' };
      const card = await board.createCard({
        title: 'Close',
        properties: { [STATUS]: 'todo', [DUE]: { from: '2099-01-31' } },
        recurrence: monthly,
      });
      if (!card) throw new Error('the card was not made');
      await settle();
      workspace.undo.clear();
      const report = vi.spyOn(workspace, 'report');

      await completeLosingAnswer(board, card.id, how);
      expect(report, 'no save failure is reported').not.toHaveBeenCalled();
      const advanced = await read(card.id);
      expect(cardProperty(advanced, STATUS)).toBe('todo');
      expect(cardProperty(advanced, DUE)).toEqual({ from: '2099-02-28' });
      const shown = board.card(card.id);
      expect(shown && cardProperty(shown, DUE), 'the screen shows what was stored').toEqual({
        from: '2099-02-28',
      });
      expect(workspace.undo.canUndo, 'the step stays').toBe(true);

      await workspace.undoLast();
      await settle();
      const undone = await read(card.id);
      expect(cardProperty(undone, STATUS)).toBe('todo');
      expect(cardProperty(undone, DUE), 'the undo gives the due date back').toEqual({
        from: '2099-01-31',
      });
    });

    it(`is stored when it made the next card, as the write said (${how})`, async () => {
      const { board, workspace, read } = await chores();
      const weekly: Recurrence = { every: 1, unit: 'week', anchor: 'due', mode: 'spawn_next' };
      const card = await board.createCard({
        title: 'Sweep',
        properties: { [STATUS]: 'todo', [DUE]: { from: '2099-01-05' } },
        recurrence: weekly,
      });
      if (!card) throw new Error('the card was not made');
      await settle();
      workspace.undo.clear();
      const report = vi.spyOn(workspace, 'report');

      await completeLosingAnswer(board, card.id, how);
      expect(report).not.toHaveBeenCalled();
      expect(cardProperty(await read(card.id), STATUS)).toBe('done');
      expect(workspace.undo.canUndo).toBe(true);
    });
  }

  for (const how of HOWS) {
    it(`is refused when the lost write completed nothing, though another completion advanced the card (${how})`, async () => {
      const { board, workspace, read } = await chores();
      const card = await board.createCard({
        title: 'Close',
        properties: { [STATUS]: 'todo', [DUE]: { from: '2099-01-31' } },
        recurrence: { every: 1, unit: 'month', anchor: 'due', mode: 'advance_due' },
      });
      if (!card) throw new Error('the card was not made');
      await settle();
      workspace.undo.clear();
      const { backend } = board.workspace;
      const patch = backend.patchCard.bind(backend);
      // Someone else completes the card meanwhile; this write is lost, not stored.
      const completedElsewhere = async (): Promise<never> => {
        await patch(board.boardId, card.id, { updatedProperties: { [STATUS]: 'done' } });
        throw new BackendError(0);
      };
      if (how === 'single')
        vi.spyOn(backend, 'patchCard').mockImplementationOnce(completedElsewhere);
      else vi.spyOn(backend, 'batchPatchCards').mockImplementationOnce(completedElsewhere);
      const report = vi.spyOn(workspace, 'report');
      if (how === 'single') await board.setCardProperty(card.id, STATUS, 'doing');
      else await setCardsProperty(board, [card.id], STATUS, 'doing');
      await settle();
      expect(report).toHaveBeenCalledWith('save', expect.any(BackendError));
      expect(cardProperty(await read(card.id), DUE), 'the other completion').toEqual({
        from: '2099-02-28',
      });
      expect(workspace.undo.canUndo).toBe(false);
    });
  }

  it('is refused when the card was not advanced: another wrote it, the write was not stored', async () => {
    const { board, workspace, read } = await chores();
    const card = await board.createCard({
      title: 'Close',
      properties: { [STATUS]: 'todo', [DUE]: { from: '2099-01-31' } },
      recurrence: { every: 1, unit: 'month', anchor: 'due', mode: 'advance_due' },
    });
    if (!card) throw new Error('the card was not made');
    await settle();
    workspace.undo.clear();
    const { backend } = board.workspace;
    vi.spyOn(backend, 'patchCard').mockImplementationOnce(() =>
      Promise.reject(new BackendError(0)),
    );
    const report = vi.spyOn(workspace, 'report');
    await board.setCardProperty(card.id, STATUS, 'done');
    await settle();
    expect(report).toHaveBeenCalledWith('save', expect.any(BackendError));
    expect(cardProperty(await read(card.id), DUE)).toEqual({ from: '2099-01-31' });
    expect(workspace.undo.canUndo).toBe(false);
  });
});
