/** What is kept on the browser, how much of it, and how what waits is sent (`lib/offline`). */
import { describe, expect, it, vi } from 'vitest';

import type { SendChange } from '$lib/offline/replay.ts';
import { memoryTables, type Tables } from '$lib/offline/tables.ts';
import {
  MAX_COPIES,
  MAX_COPY_LENGTH,
  MAX_DECK_CARDS,
  MAX_WAITING,
  openVault,
  Vault,
} from '$lib/offline/vault.ts';
import type { ChangeWaiting, CopyPlace } from '$lib/state/offline.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { TripSnapshot } from '$lib/state/trip-types.ts';

import { article, deckOf, flashcard, NOW } from './offline-fixtures.ts';

const DECK = { kind: 'fsrsDecks', workspaceId: 'team', ids: [] } as const;
const articleAt = (id: string, workspaceId = 'team') =>
  ({ kind: 'readerArticles', workspaceId, ids: [id] }) as const;
const cardOf = (change: ChangeWaiting) =>
  change.kind === 'fsrs_review' ? change.cardId : change.itemId;

/** Tables that outlive the page, as the browser's do. */
const disk = (): Tables => ({ ...memoryTables(), lasting: true });

/** A vault over `tables` whose clock moves on a millisecond each time it is read. */
function vaultOf(send: SendChange = () => Promise.resolve(undefined), tables = disk()) {
  let now = NOW;
  const [newRun, clock] = [() => send, () => ++now];
  const open = (ownerId = 'ada') => new Vault(tables, ownerId, newRun, clock);
  return { open, vault: open() };
}

/** A vault with `ids` in the deck, each reviewed without a connection. */
async function reviewedOffline(send: SendChange, ids: string[]) {
  const { vault } = vaultOf(send);
  await vault.keep(DECK, deckOf(ids.map((id) => flashcard(id))));
  for (const id of ids) await vault.reviewLater('team', id, 'good');
  return vault;
}

describe('the copies', () => {
  const kinds = ['wikiPages', 'tripSnapshots', 'tripNotes', 'readerArticles'] as const;
  it.each(kinds)('gives up the %s used longest ago past the most an owner has', async (kind) => {
    const { open, vault } = vaultOf();
    const place = (id: string): CopyPlace => ({ kind, workspaceId: 'team', ids: [id] });
    const value = { id: 'any' } as unknown as TripSnapshot;
    await open('bob').keep(place('of bob'), value);
    for (let at = 0; at < MAX_COPIES[kind]; at += 1) await vault.keep(place(String(at)), value);
    // Read again, the first is no more the one used longest ago.
    await vault.copy(place('0'));
    await vault.keep(place('one more'), value);
    expect(await vault.copy(place('1'))).toBeUndefined();
    for (const id of ['0', '2', 'one more']) expect(await vault.copy(place(id))).toBeDefined();
    expect(await open('bob').copy(place('of bob'))).toBeDefined();
  });

  it('keeps no copy past its length, nor the shorter one it was; of a deck, the first that fit', async () => {
    const { vault } = vaultOf();
    expect(await vault.keep(articleAt('a'), article('a'))).toBe(true);
    const long = { ...article('a'), contentMarkdown: 'x'.repeat(MAX_COPY_LENGTH) };
    expect(await vault.keep(articleAt('a'), long)).toBe(false);
    expect(await vault.copy(articleAt('a'))).toBeUndefined();
    const back = 'x'.repeat(MAX_COPY_LENGTH / 3);
    await vault.keep(DECK, deckOf(['a', 'b', 'c', 'd'].map((id) => flashcard(id, { back }))));
    expect((await vault.copy(DECK))?.value.cards.map((card) => card.id)).toEqual(['a', 'b']);
  });

  it('keeps so many cards of a deck, and those reviewed here as they are here', async () => {
    const { vault } = vaultOf();
    const cards = Array.from({ length: MAX_DECK_CARDS + 1 }, (_, at) => flashcard(String(at)));
    await vault.keep(DECK, deckOf(cards));
    await vault.reviewLater('team', '7', 'again');
    await vault.keep(DECK, deckOf(cards));
    const kept = (await vault.copy(DECK))?.value.cards ?? [];
    expect(kept).toHaveLength(MAX_DECK_CARDS);
    const seven = kept.filter((card) => card.id === '7');
    expect(seven).toMatchObject([{ state: 'relearning', lapses: 1, reps: 4 }]);
    expect(seven[0]?.dueAt).toBeGreaterThan(NOW + 600_000);
  });

  it('prunes what is of another owner or of a workspace not among those named', async () => {
    const { open, vault } = vaultOf();
    await open('bob').keep(articleAt('a'), article('a'));
    for (const team of ['team', 'left']) {
      await vault.keep(articleAt('a', team), article('a'));
      await vault.readLater(team, 'a', true);
    }
    await open('bob').readLater('team', 'a', true);
    // What was the owner's own is told, for them to know that it was given up.
    expect(await vault.prune(new Set(['team']))).toMatchObject([{ workspaceId: 'left' }]);
    expect(await open('bob').copy(articleAt('a'))).toBeUndefined();
    expect(await vault.copy(articleAt('a', 'left'))).toBeUndefined();
    expect(await vault.copy(articleAt('a'))).toBeDefined();
    expect((await vault.waiting()).map((one) => one.workspaceId)).toEqual(['team']);
  });
});

describe('a storage that gives no room', () => {
  it('takes nothing more once it is full, and still gives what it has', async () => {
    const tables = disk();
    const refuse = () => Promise.reject(new DOMException('full', 'QuotaExceededError'));
    const full: Tables = {
      ...tables,
      run: (act) => tables.run((tx) => act({ ...tx, putCopy: refuse, addToQueue: refuse })),
    };
    await vaultOf(undefined, tables).vault.keep(DECK, deckOf([flashcard('c')]));
    const { vault } = vaultOf(undefined, full);
    expect(await vault.keep(articleAt('a'), article('a'))).toBe(false);
    expect((await vault.copy(DECK))?.value.cards).toHaveLength(1);
    expect(await vault.reviewLater('team', 'c', 'good')).toBeUndefined();
    expect(await vault.waiting()).toEqual([]);
  });

  const refused = () => {
    throw new DOMException('no', 'SecurityError');
  };
  it.each([
    ['is not there', undefined],
    ['is refused', { open: refused }],
  ])('keeps copies for the page alone where it %s, and takes no change', async (_, indexedDB) => {
    vi.stubGlobal('indexedDB', indexedDB);
    const vault = await openVault('ada', vi.fn(), vi.fn());
    vi.unstubAllGlobals();
    await vault.keep(DECK, deckOf([flashcard('c')]));
    expect((await vault.copy(DECK))?.value.cards).toHaveLength(1);
    expect(await vault.reviewLater('team', 'c', 'good')).toBeUndefined();
  });

  it('refuses a change past the most that wait, and gives up none of them', async () => {
    const ids = Array.from({ length: MAX_WAITING }, (_, at) => String(at));
    const vault = await reviewedOffline(vi.fn(), ids);
    expect(await vault.reviewLater('team', '0', 'good')).toBeUndefined();
    expect((await vault.waiting()).map(cardOf)).toEqual(ids);
  });
});

describe('the changes that wait', () => {
  it('takes a later change of an article into the one that waits', async () => {
    const { vault } = vaultOf();
    for (const id of ['a', 'b']) await vault.keep(articleAt(id), article(id));
    await vault.readLater('team', 'a', true);
    await vault.readLater('team', 'b', true);
    await vault.keepProgress('team', 'a', 0.4);
    await vault.readLater('team', 'a', false);
    expect(await vault.waiting()).toMatchObject([
      { kind: 'reader_progress', itemId: 'a', isRead: false, progress: 0.4 },
      { kind: 'reader_progress', itemId: 'b', isRead: true },
    ]);
    // How far it was read outlives a newer copy of the article.
    await vault.keep(articleAt('a'), article('a'));
    expect(await vault.progress('team', 'a')).toBe(0.4);
  });

  it('lets no answer asked for before an article was marked take that mark out', async () => {
    const { vault } = vaultOf();
    await vault.keep(articleAt('a'), article('a'));
    await vault.readLater('team', 'a', true);
    await vault.keepItem(article('a').item, NOW + 1);
    expect((await vault.copy(articleAt('a')))?.value.item.isRead).toBe(true);
    expect(await vault.waiting()).toMatchObject([{ updatedAt: NOW + 2 }]);
    // Read further since, which marks nothing.
    await vault.keepProgress('team', 'a', 0.5);
    await vault.keepItem(article('a').item, NOW + 2);
    expect(await vault.waiting()).toEqual([]);
  });

  it('tells a review given between two runs from those the server has', async () => {
    const send = vi.fn<SendChange>().mockRejectedValue(new BackendError(0));
    const vault = await reviewedOffline(send, ['c', 'c']);
    send.mockResolvedValueOnce(flashcard('c', { reps: 4 }));
    await vault.send();
    await vault.reviewLater('team', 'c', 'good');
    expect(await vault.waiting()).toMatchObject([{ reps: 4 }, { reps: 5, dueAt: null }]);
  });

  it('are sent by one tab, not by two at once', async () => {
    let locks = 1;
    const request = (_name: string, _how: object, run: (lock: unknown) => unknown) =>
      Promise.resolve(run(locks-- > 0 ? {} : null));
    vi.stubGlobal('navigator', { locks: { request } });
    const send = vi.fn<SendChange>(() => Promise.resolve(undefined));
    const { open, vault } = vaultOf(send);
    await vault.keep(articleAt('a'), article('a'));
    await vault.readLater('team', 'a', true);
    const [came, other] = await Promise.all([vault.send(), open().send()]);
    vi.unstubAllGlobals();
    expect([came?.sent, other, send.mock.calls.length]).toEqual([1, undefined, 1]);
  });

  it('sends them in order, each once the one before is answered', async () => {
    const log: string[] = [];
    const ids = ['c1', 'c2', 'c1'];
    const vault = await reviewedOffline(async (change) => {
      log.push(`send ${cardOf(change)}`);
      await new Promise((resolve) => setTimeout(resolve, 0));
      log.push(`answered ${cardOf(change)}`);
      return flashcard(cardOf(change), { stability: 12 });
    }, ids);
    expect(await vault.send()).toEqual({ sent: 3, refused: [], closed: [] });
    expect(log).toEqual(ids.flatMap((id) => [`send ${id}`, `answered ${id}`]));
    expect(await vault.waiting()).toEqual([]);
    // The server's own card takes the place of the one reckoned here.
    expect((await vault.copy(DECK))?.value.cards[0]?.stability).toBe(12);
  });

  const refusals = [400, 403, 404, 409, 422] as const;
  it.each(refusals)('gives up one refused with %i, and goes on', async (status) => {
    const send = vi.fn<SendChange>(() => Promise.resolve(undefined));
    send.mockRejectedValueOnce(new BackendError(status));
    const vault = await reviewedOffline(send, ['c1', 'c2']);
    const came = await vault.send();
    expect([came?.sent, came?.refused.map(cardOf)]).toEqual([1, ['c1']]);
    expect(await vault.waiting()).toEqual([]);
  });

  const over = new BackendError(401);
  it.each([
    ['no answer', new BackendError(0), []],
    ['a lost connection', new TypeError('Failed to fetch'), []],
    ['too many requests', new BackendError(429), []],
    ['trouble of the server', new BackendError(503), []],
    ['the end of the session, which it tells of', over, [over]],
  ])('stops at %s and keeps the rest', async (_, error, closed) => {
    const send = vi.fn<SendChange>().mockResolvedValueOnce(undefined).mockRejectedValue(error);
    const vault = await reviewedOffline(send, ['c1', 'c2', 'c3']);
    expect(await vault.send()).toEqual({ sent: 1, refused: [], closed });
    expect((await vault.waiting()).map(cardOf)).toEqual(['c2', 'c3']);
    expect(send).toHaveBeenCalledTimes(2);
  });

  it('lets go of a workspace closed to the session, and sends what is of the others', async () => {
    const closed = new BackendError(401, { reason: 'sso_required', orgId: 'o' });
    const send = vi.fn<SendChange>().mockRejectedValueOnce(closed).mockResolvedValue(undefined);
    const { vault } = vaultOf(send);
    for (const team of ['locked', 'team']) {
      await vault.keep(articleAt('a', team), article('a'));
      await vault.readLater(team, 'a', true);
    }
    const refused = [expect.objectContaining({ workspaceId: 'locked' })];
    expect(await vault.send()).toEqual({ sent: 1, refused, closed: [closed] });
    expect(await vault.copy(articleAt('a', 'locked'))).toBeUndefined();
    expect(await vault.waiting()).toEqual([]);
  });

  it('sends again what was changed while it was on its way', async () => {
    const { vault } = vaultOf(async (change) => {
      if (change.kind === 'reader_progress' && change.isRead) {
        await vault.readLater('team', 'a', false);
      }
      return undefined;
    });
    await vault.keep(articleAt('a'), article('a'));
    await vault.readLater('team', 'a', true);
    expect((await vault.send())?.sent).toBe(2);
    expect(await vault.waiting()).toEqual([]);
  });
});
