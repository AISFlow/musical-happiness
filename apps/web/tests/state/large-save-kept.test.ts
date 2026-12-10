/**
 * A large write the server did not read, for room (429 `large_bodies_busy`) or
 * pace (408 `request_too_slow`), after it was sent again for a while
 * (`large-bodies.ts`), keeps what the reader wrote where they wrote it: the
 * card's text stays as written, not taken back, and the reader is told it is
 * not saved yet; so do the cards of a change of several at once. A refusal for
 * any other reason still takes the write back.
 */
import { describe, expect, it, vi } from 'vitest';

import { BackendError } from '$lib/state/backend.ts';
import { setCardsProperty } from '$lib/state/board-bulk.ts';

import { boardOpened, settle, setup } from './support.ts';

const NOTE = 'note';
const LONG = 'x'.repeat(70 * 1024);

/** The small board with a text property, open, and a card on it with no step to undo. */
async function noted() {
  const made = setup();
  const found = [...made.world.containers.values()].find((board) => board.title === 'Small');
  if (!found) throw new Error('the seed has no such board');
  await made.backend.patchContainer(found.id, {
    updatedCardProperties: [{ id: NOTE, name: 'Note', type: 'text', options: [] }],
  });
  await made.workspace.load();
  const board = await boardOpened(made.workspace, found.id);
  const card = await board.createCard({ title: 'Long' });
  if (!card) throw new Error('the card was not made');
  await settle();
  return { ...made, board, cardId: card.id };
}

describe('a large write the server did not read', () => {
  for (const [status, reason] of [
    [429, 'large_bodies_busy'],
    [408, 'request_too_slow'],
  ] as const) {
    it(`stays as written, and is told not saved yet (${reason})`, async () => {
      const { board, backend, workspace, cardId } = await noted();
      vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(new BackendError(status, { reason }));
      await board.setCardProperty(cardId, NOTE, LONG);
      await settle();
      expect(board.card(cardId)?.fields.properties[NOTE]).toBe(LONG);
      expect(workspace.problems.map((problem) => problem.error?.reason)).toEqual([reason]);
    });
  }

  it('stays as written on every card of a change of several at once', async () => {
    const { board, backend, workspace, cardId } = await noted();
    const other = await board.createCard({ title: 'Long too' });
    if (!other) throw new Error('the card was not made');
    await settle();
    vi.spyOn(backend, 'batchPatchCards').mockRejectedValueOnce(
      new BackendError(429, { reason: 'large_bodies_busy' }),
    );
    await setCardsProperty(board, [cardId, other.id], NOTE, LONG).catch(() => undefined);
    await settle();
    expect(board.card(cardId)?.fields.properties[NOTE]).toBe(LONG);
    expect(board.card(other.id)?.fields.properties[NOTE]).toBe(LONG);
    expect(workspace.problems.map((problem) => problem.error?.reason)).toEqual([
      'large_bodies_busy',
    ]);
  });

  it('is taken back on the cards of a change of several when refused for another reason', async () => {
    const { board, backend, cardId } = await noted();
    const other = await board.createCard({ title: 'Long too' });
    if (!other) throw new Error('the card was not made');
    await settle();
    vi.spyOn(backend, 'batchPatchCards').mockRejectedValueOnce(
      new BackendError(400, { reason: 'invalid' }),
    );
    await setCardsProperty(board, [cardId, other.id], NOTE, LONG).catch(() => undefined);
    await settle();
    expect(board.card(cardId)?.fields.properties[NOTE]).toBeUndefined();
    expect(board.card(other.id)?.fields.properties[NOTE]).toBeUndefined();
  });

  it('is taken back when it was refused for another reason', async () => {
    const { board, backend, cardId } = await noted();
    vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(
      new BackendError(400, { reason: 'invalid' }),
    );
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();
    expect(board.card(cardId)?.fields.properties[NOTE]).toBeUndefined();
  });
});

/** The note of `cardId` as the backend stores it. */
async function stored(made: Awaited<ReturnType<typeof noted>>, cardId: string): Promise<unknown> {
  const cards = await made.backend.cards(made.board.boardId);
  return cards.find((card) => card.id === cardId)?.fields.properties[NOTE];
}

const BUSY = () => new BackendError(429, { reason: 'large_bodies_busy' });

describe('a large write kept unsaved', () => {
  it('is stored when saved again, and kept in memory only until then', async () => {
    const made = await noted();
    const { board, backend, workspace, cardId } = made;
    vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(BUSY());
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();
    expect([await stored(made, cardId), workspace.keptSaves.count]).toEqual([undefined, 1]);
    const storage = JSON.stringify([Object.entries(localStorage), Object.entries(sessionStorage)]);
    expect(storage).not.toContain(LONG.slice(0, 64));

    await workspace.keptSaves.saveAgain();
    await settle();
    expect(await stored(made, cardId)).toBe(LONG);
    expect(board.card(cardId)?.fields.properties[NOTE]).toBe(LONG);
    expect(workspace.keptSaves.count).toBe(0);
  });

  it('stays shown over a newer version of its card, and goes with the card’s next write', async () => {
    const made = await noted();
    const { board, backend, workspace, cardId } = made;
    vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(BUSY());
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();
    const newer = (await backend.cards(board.boardId)).find((card) => card.id === cardId);
    if (!newer) throw new Error('the card is not stored');
    board.receiveCards([{ ...newer, title: 'Named elsewhere', updatedAt: newer.updatedAt + 1 }]);
    expect(board.card(cardId)?.title).toBe('Named elsewhere');
    expect(board.card(cardId)?.fields.properties[NOTE]).toBe(LONG);

    await board.setCardTitle(cardId, 'Named here');
    await settle();
    expect(await stored(made, cardId)).toBe(LONG);
    expect(workspace.keptSaves.count).toBe(0);
  });

  it('is stored on every card of a change of several when saved again', async () => {
    const made = await noted();
    const { board, backend, workspace, cardId } = made;
    const other = await board.createCard({ title: 'Long too' });
    if (!other) throw new Error('the card was not made');
    await settle();
    vi.spyOn(backend, 'batchPatchCards').mockRejectedValueOnce(BUSY());
    await setCardsProperty(board, [cardId, other.id], NOTE, LONG).catch(() => undefined);
    await settle();
    expect(workspace.keptSaves.count).toBe(2);

    await workspace.keptSaves.saveAgain();
    await settle();
    expect([await stored(made, cardId), await stored(made, other.id)]).toEqual([LONG, LONG]);
    expect(workspace.keptSaves.count).toBe(0);
  });
});
