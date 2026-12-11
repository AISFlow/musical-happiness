/**
 * A large write the server did not read, for room (429 `large_bodies_busy`) or
 * pace (408 `request_too_slow`), after it was sent again for a while
 * (`large-bodies.ts`), keeps what the reader wrote where they wrote it: the
 * card's text stays as written, not taken back, and marked not saved yet (the
 * shell's line tells it once it is no longer sent again by itself); so do the
 * cards of a change of several at once. A refusal for any other reason still
 * takes the write back. What is kept is never folded into a later write: that
 * goes as it was made, and the kept value is sent again by itself, a field a
 * request, unless a write begun later stored that field.
 */
import { describe, expect, it, vi } from 'vitest';

import { dateOfUtc } from '$lib/logic/dates.ts';
import { monthDayOf } from '$lib/logic/diary-days.ts';
import { BackendError } from '$lib/state/backend.ts';
import { setCardsProperty } from '$lib/state/board-bulk.ts';
import { DiaryStore, firstDiary } from '$lib/state/diary.svelte.ts';
// Loaded before a room is opened, as the page has it by then (`diary-notes.test.ts` too).
import '$lib/state/memory/rooms.ts';

import { boardOpened, settle, setup, text } from './support.ts';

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
    it(`stays as written, and is marked not saved yet (${reason})`, async () => {
      const { board, backend, workspace, cardId } = await noted();
      vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(new BackendError(status, { reason }));
      await board.setCardProperty(cardId, NOTE, LONG);
      await settle();
      expect(board.card(cardId)?.fields.properties[NOTE]).toBe(LONG);
      expect([workspace.keptSaves.keys.has(cardId), workspace.problems]).toEqual([true, []]);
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
    expect([...workspace.keptSaves.keys].sort()).toEqual([cardId, other.id].sort());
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
    expect([await stored(made, cardId), workspace.keptSaves.keys.size]).toEqual([undefined, 1]);
    const storage = JSON.stringify([Object.entries(localStorage), Object.entries(sessionStorage)]);
    expect(storage).not.toContain(LONG.slice(0, 64));

    await workspace.keptSaves.saveAgain();
    await settle();
    expect(await stored(made, cardId)).toBe(LONG);
    expect(board.card(cardId)?.fields.properties[NOTE]).toBe(LONG);
    expect(workspace.keptSaves.keys.size).toBe(0);
  });

  it('stays shown, and only it, over a newer version of its card, received or read again', async () => {
    const made = await noted();
    const { board, backend, cardId } = made;
    vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(BUSY());
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();
    const newer = (await backend.cards(board.boardId)).find((card) => card.id === cardId);
    if (!newer) throw new Error('the card is not stored');
    board.receiveCards([{ ...newer, title: 'Named elsewhere', updatedAt: newer.updatedAt + 1 }]);
    expect(board.card(cardId)?.title).toBe('Named elsewhere');
    expect(board.card(cardId)?.fields.properties[NOTE]).toBe(LONG);

    const another = await board.createCard({ title: 'Another' });
    if (!another) throw new Error('the card was not made');
    await settle();
    const [kept, accepted] = (await backend.cards(board.boardId))
      .filter((card) => card.id === cardId || card.id === another.id)
      .sort((a) => (a.id === cardId ? -1 : 1));
    if (!kept || !accepted) throw new Error('the cards are not stored');
    board.receiveCards([
      { ...kept, title: 'Named with another', updatedAt: kept.updatedAt + 2 },
      { ...accepted, title: 'Another, renamed', updatedAt: accepted.updatedAt + 1 },
    ]);
    expect([board.card(cardId)?.title, board.card(cardId)?.fields.properties[NOTE]]).toEqual([
      'Named with another',
      LONG,
    ]);

    await backend.patchCard(board.boardId, cardId, { title: 'Named again' });
    await board.refresh();
    await settle();
    expect(board.card(cardId)?.title).toBe('Named again');
    expect(board.card(cardId)?.fields.properties[NOTE]).toBe(LONG);
  });

  it('does not go with the card’s next write, which is not held behind it', async () => {
    const made = await noted();
    const { board, backend, workspace, cardId } = made;
    vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(BUSY());
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();

    await board.setCardTitle(cardId, 'Named here');
    await settle();
    const card = (await backend.cards(board.boardId)).find((one) => one.id === cardId);
    expect([card?.title, card?.fields.properties[NOTE]]).toEqual(['Named here', undefined]);
    expect(board.card(cardId)?.fields.properties[NOTE]).toBe(LONG);
    expect(workspace.keptSaves.keys.size).toBe(1);

    await workspace.keptSaves.saveAgain();
    await settle();
    expect(await stored(made, cardId)).toBe(LONG);
    expect(workspace.keptSaves.keys.size).toBe(0);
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
    expect(workspace.keptSaves.keys.size).toBe(2);

    await workspace.keptSaves.saveAgain();
    await settle();
    expect([await stored(made, cardId), await stored(made, other.id)]).toEqual([LONG, LONG]);
    expect(workspace.keptSaves.keys.size).toBe(0);
  });
});

describe('a large write kept unsaved, and what came after it', () => {
  it('is neither asked for nor sent once its card is gone', async () => {
    const { board, backend, workspace, cardId } = await noted();
    const patching = vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(BUSY());
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();
    expect([workspace.keptSaves.keys.size, workspace.keptSaves.asks]).toEqual([1, true]);

    await board.deleteCards([cardId]);
    await settle();
    expect(workspace.keptSaves.asks).toBe(false);
    await workspace.keptSaves.saveAgain();
    expect(workspace.keptSaves.keys.size).toBe(0);
    expect(patching).toHaveBeenCalledTimes(1);
  });

  it('gives way to the same value set on several cards at once, stored', async () => {
    const made = await noted();
    const { board, backend, workspace, cardId } = made;
    vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(BUSY());
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();

    await setCardsProperty(board, [cardId], NOTE, 'short');
    await settle();
    expect(board.card(cardId)?.fields.properties[NOTE]).toBe('short');
    expect(workspace.keptSaves.keys.size).toBe(0);
    await workspace.keptSaves.saveAgain();
    expect(await stored(made, cardId)).toBe('short');
  });

  it('is the later of two writes of a value, refused in either order', async () => {
    const LATER = 'y'.repeat(70 * 1024);
    for (const laterFirst of [false, true]) {
      const made = await noted();
      const { board, backend, workspace, cardId } = made;
      const refusals: (() => void)[] = [];
      const patching = vi.spyOn(backend, 'patchCard').mockImplementation(
        () =>
          new Promise((_, refuse) => {
            refusals.push(() => {
              refuse(BUSY());
            });
          }),
      );
      const earlier = board.setCardProperty(cardId, NOTE, LONG);
      await settle();
      const later = board.setCardProperty(cardId, NOTE, LATER);
      await settle();
      const [first, second] = laterFirst ? [refusals[1], refusals[0]] : refusals;
      first?.();
      await settle();
      second?.();
      await Promise.all([earlier, later]);
      await settle();
      expect(board.card(cardId)?.fields.properties[NOTE], `later first: ${laterFirst}`).toBe(LATER);

      patching.mockRestore();
      await workspace.keptSaves.saveAgain();
      await settle();
      expect(await stored(made, cardId), `later first: ${laterFirst}`).toBe(LATER);
    }
  });

  it('stays kept through a later change of its card, which undoes as it was made', async () => {
    const made = await noted();
    const { board, backend, workspace, cardId } = made;
    vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(BUSY());
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();
    await board.setCardTitle(cardId, 'Named here');
    await settle();

    await workspace.undoLast();
    await settle();
    const card = (await backend.cards(board.boardId)).find((one) => one.id === cardId);
    expect([card?.title, card?.fields.properties[NOTE]]).toEqual(['Long', undefined]);
    expect([board.card(cardId)?.fields.properties[NOTE], workspace.keptSaves.keys.size]).toEqual([
      LONG,
      1,
    ]);
  });

  it('gives way to a write of its field begun after it and stored before its refusal', async () => {
    const made = await noted();
    const { board, backend, workspace, cardId } = made;
    const other = await board.createCard({ title: 'Long too' });
    if (!other) throw new Error('the card was not made');
    await settle();
    let refuse = (): void => undefined;
    vi.spyOn(backend, 'batchPatchCards').mockImplementationOnce(
      () =>
        new Promise((_, refused) => {
          refuse = () => {
            refused(BUSY());
          };
        }),
    );
    const several = setCardsProperty(board, [cardId, other.id], NOTE, LONG).catch(() => undefined);
    await settle();
    const one = board.setCardProperty(cardId, NOTE, 'short');
    await settle();
    refuse();
    await Promise.all([several, one]);
    await settle();
    await workspace.keptSaves.saveAgain();
    await settle();
    expect([await stored(made, cardId), await stored(made, other.id)]).toEqual(['short', LONG]);
    expect(board.card(cardId)?.fields.properties[NOTE]).toBe('short');
  });

  it('is not saved again over a write of its field begun later and still under way', async () => {
    const made = await noted();
    const { board, backend, workspace, cardId } = made;
    const other = await board.createCard({ title: 'Long too' });
    if (!other) throw new Error('the card was not made');
    await settle();
    vi.spyOn(backend, 'patchCard').mockRejectedValueOnce(BUSY());
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();
    const batch = backend.batchPatchCards.bind(backend);
    let release = (): void => undefined;
    // The server stores the change of several at once; its answer comes late.
    const batching = vi
      .spyOn(backend, 'batchPatchCards')
      .mockImplementationOnce(async (...args) => {
        const answer = await batch(...args);
        return new Promise((resolve) => {
          release = () => {
            resolve(answer);
          };
        });
      });
    const several = setCardsProperty(board, [cardId, other.id], NOTE, 'short');
    await settle();
    expect(batching).toHaveBeenCalledTimes(1);
    const saving = workspace.keptSaves.saveAgain();
    await settle();
    release();
    await Promise.all([several, saving]);
    await settle();
    await workspace.keptSaves.saveAgain();
    await settle();
    expect(await stored(made, cardId)).toBe('short');
    expect(workspace.keptSaves.keys.size).toBe(0);
  });

  it('is kept per card and per field when a change of several was refused', async () => {
    const made = await noted();
    const { board, backend, workspace, cardId } = made;
    const other = await board.createCard({ title: 'Long too' });
    if (!other) throw new Error('the card was not made');
    await settle();
    vi.spyOn(backend, 'batchPatchCards').mockRejectedValueOnce(BUSY());
    await setCardsProperty(board, [cardId, other.id], NOTE, LONG).catch(() => undefined);
    await settle();

    await board.setCardProperty(cardId, NOTE, 'short');
    await settle();
    await workspace.keptSaves.saveAgain();
    await settle();
    expect([await stored(made, cardId), await stored(made, other.id)]).toEqual(['short', LONG]);
    expect(workspace.keptSaves.keys.size).toBe(0);
  });

  it('stays kept and shown when a later write of its card is refused for another reason', async () => {
    const { board, backend, workspace, cardId } = await noted();
    vi.spyOn(backend, 'patchCard')
      .mockRejectedValueOnce(BUSY())
      .mockRejectedValueOnce(new BackendError(400, { reason: 'invalid' }));
    await board.setCardProperty(cardId, NOTE, LONG);
    await settle();
    await board.setCardTitle(cardId, 'Refused').catch(() => undefined);
    await settle();
    expect([board.card(cardId)?.title, board.card(cardId)?.fields.properties[NOTE]]).toEqual([
      'Long',
      LONG,
    ]);
    expect(workspace.keptSaves.keys.size).toBe(1);
  });
});

/** The reader's own space open, its diary's page on today. */
async function aDay() {
  const made = setup();
  const own = (await made.backend.workspaces()).find((space) => space.kind === 'personal');
  if (!own) throw new Error('no own space');
  await made.workspace.load(own.id);
  const diary = await firstDiary(made.workspace);
  if (!diary) throw new Error('no diary');
  const store = new DiaryStore(made.workspace, diary.id);
  const today = dateOfUtc(made.world.now());
  await store.show(monthDayOf(today));
  const entry = store.day(today);
  entry.openBody();
  entry.write(text('가'.repeat(40_000)));
  await vi.waitFor(() => {
    expect(entry.entry).toBeDefined();
  });
  return { ...made, diary, store, entry };
}

describe('a diary day’s large first text kept unsaved', () => {
  it('is stored when saved again', async () => {
    const { backend, workspace, store, entry } = await aDay();
    const patching = vi.spyOn(backend.diary, 'patchEntry').mockRejectedValueOnce(BUSY());
    entry.closeBody();
    await vi.waitFor(() => {
      expect(entry.unsaved).toBe(true);
    });
    expect([workspace.keptSaves.keys.size, workspace.keptSaves.asks]).toEqual([1, true]);

    await workspace.keptSaves.saveAgain();
    expect([entry.unsaved, entry.draft, workspace.keptSaves.keys.size]).toEqual([false, null, 0]);
    expect(patching).toHaveBeenCalledTimes(2);
    store.close();
  });

  it('is told, kept, and no longer sent by itself when sent again and refused for another reason', async () => {
    const { workspace, backend, store, entry } = await aDay();
    const invalid = new BackendError(400, { reason: 'invalid' });
    const patching = vi
      .spyOn(backend.diary, 'patchEntry')
      .mockRejectedValueOnce(BUSY())
      .mockRejectedValueOnce(invalid);
    entry.closeBody();
    await vi.waitFor(() => {
      expect(workspace.keptSaves.keys.size).toBe(1);
    });
    await workspace.keptSaves.saveAgain();
    expect(workspace.problems.map((problem) => problem.error)).toEqual([invalid]);
    expect([workspace.keptSaves.keys.size, workspace.keptSaves.told]).toEqual([1, BUSY()]);
    expect([patching.mock.calls.length, entry.unsaved]).toEqual([2, true]);
    store.close();
  });

  it('is neither asked for nor sent once the day has lost its entry', async () => {
    const { backend, workspace, store, entry } = await aDay();
    const patching = vi.spyOn(backend.diary, 'patchEntry').mockRejectedValueOnce(BUSY());
    entry.closeBody();
    await vi.waitFor(() => {
      expect(entry.unsaved).toBe(true);
    });
    entry.lose();
    expect(workspace.keptSaves.asks).toBe(false);
    const sent = patching.mock.calls.length;
    await workspace.keptSaves.saveAgain();
    expect(workspace.keptSaves.keys.size).toBe(0);
    expect(patching.mock.calls.length).toBe(sent);
    store.close();
  });
});
