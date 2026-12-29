/** An edit the server took: neither a list read before it nor the deck kept offline undoes it. */
import { expect, it, vi } from 'vitest';

import { ServerFsrs } from '$lib/api/fsrs.ts';
import type { Http } from '$lib/api/http.ts';
import { memoryTables } from '$lib/offline/tables.ts';
import { Vault } from '$lib/offline/vault.ts';
import { FsrsStore } from '$lib/state/fsrs.svelte.ts';
import { Offline } from '$lib/state/offline.svelte.ts';

import { deckOf, flashcard, NOW } from '../../state/offline-fixtures.ts';
import { settle, setup } from '../../state/support.ts';
import { holdNext } from '../../support/held.ts';

it.each([
  ['the same', {}],
  ['another', { dueOnly: true }],
])('reads again a list of %s query asked for while a card was saved', async (_, query) => {
  const { workspace, world } = setup();
  const api = await workspace.backend.fsrs?.();
  if (!api) throw new Error('expected a deck');
  const [old, edited] = [flashcard('c', { front: 'Old' }), flashcard('c', { front: 'New' })];
  const list = vi.spyOn(api, 'listCards').mockResolvedValueOnce(deckOf([old]));
  const store = new FsrsStore(workspace);
  await store.load(world.workspace.id);
  const patching = holdNext(vi.spyOn(api, 'patchCard'));
  const reading = holdNext(list);
  list.mockResolvedValue(deckOf([edited]));

  const saved = store.patch(world.workspace.id, 'c', { front: 'New' });
  await settle();
  const read = store.load(world.workspace.id, query);
  await settle();
  patching.answer(edited);
  await saved;
  reading.answer(deckOf([old]));
  await read;
  await settle();
  expect(store.cards.map(({ front }) => front)).toEqual(['New']);
  expect([store.status, list.mock.calls.length]).toEqual(['ready', 3]);
  expect(list.mock.lastCall?.[1]).toEqual(query);
});

/** The FSRS client of a page with the card `c` in the deck it keeps, and a server that is there or not. */
async function online() {
  const tables = { ...memoryTables(), lasting: true };
  const offline = new Offline((owner) =>
    Promise.resolve(
      new Vault(
        tables,
        owner,
        () => () => Promise.resolve(undefined),
        () => NOW,
      ),
    ),
  );
  await offline.session('ada', [{ id: 'team', title: 'Team', orgId: 'o', kind: 'shared' }]);
  const request = vi.fn((): Promise<unknown> => Promise.resolve(deckOf([flashcard('c')])));
  const fsrs = new ServerFsrs({ request } as unknown as Http, offline);
  const read = async () => (await fsrs.listCards('team', { dueOnly: true })).cards;
  await read();
  await settle();
  const cut = () => request.mockRejectedValue(new TypeError('Failed to fetch'));
  return { cut, fsrs, read, request };
}
const EDIT = { front: 'New {{c2::front}}', back: 'New back', clozeIndex: 2, tags: ['new'] };

it('has the card as it was edited once the connection drops', async () => {
  const { cut, fsrs, read, request } = await online();
  request.mockResolvedValueOnce(flashcard('c', EDIT));
  await fsrs.patchCard('team', 'c', EDIT);
  cut();
  expect(await read()).toMatchObject([{ id: 'c', ...EDIT }]);
});

it('has it reworded and still reviewed where a review of it waits to be sent', async () => {
  const { cut, fsrs, read, request } = await online();
  cut();
  const { card } = await fsrs.reviewCard('team', 'c', 'good');
  expect(card).toMatchObject({ reps: 4, lastReviewAt: NOW });
  request.mockResolvedValueOnce(flashcard('c', { ...EDIT, updatedAt: NOW + 1 }));
  await fsrs.patchCard('team', 'c', EDIT);
  // Due once more by now: the clock of the vault stands years ago.
  expect(await read()).toEqual([{ ...card, ...EDIT, updatedAt: NOW + 1 }]);
});
