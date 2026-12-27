/**
 * What the server backend and the session make of the copies kept on the browser: when one
 * stands in for an answer, what is never kept, and when all of it goes.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ServerBackend } from '$lib/api/backend.ts';
import { COPY_KINDS, type Tables } from '$lib/offline/tables.ts';
import { TripStore } from '$lib/state/trip.svelte.ts';
import type { WorkspaceInfo } from '$lib/state/workspace-types.ts';

import { article, deckOf, flashcard, NOW } from './offline-fixtures.ts';
import { settle } from './support.ts';

/** The browser's database: it outlives a backend, and `indexedDB.deleteDatabase` empties it. */
const disk = vi.hoisted(() => ({ tables: undefined as Tables | undefined, deleted: 0 }));
vi.mock('$lib/offline/idb-tables.ts', async () => {
  const { memoryTables } = await import('$lib/offline/tables.ts');
  const made = () => ({ ...memoryTables(), lasting: true, close: () => undefined });
  return { openIdbTables: () => Promise.resolve((disk.tables ??= made())) };
});

const team: WorkspaceInfo = { id: 'team', title: 'Team', orgId: 'o', kind: 'shared' };
const ends = vi.fn();
let sent: string[];
let lastBody: unknown;
/** What the server answers, by `METHOD path`; no answer comes for the rest. */
let answers: Record<string, unknown>;

const CARDS = 'GET /w/team/learning/fsrs/cards';
const REVIEW = 'POST /w/team/learning/fsrs/cards/c/review';
const SOURCE = 'GET /w/team/learning/fsrs/cards/c/source';
const ARTICLE = 'GET /w/team/reader/items/a';

function answerOf(line: string): Response {
  const body = answers[line];
  if (body === undefined) throw new TypeError('Failed to fetch');
  const status = typeof body === 'number' ? body : 200;
  const headers = { 'Content-Type': `application/${status === 200 ? '' : 'problem+'}json` };
  const reason = status === 412 ? 'another_account' : undefined;
  const problem = { type: '/problems/x', title: 'Refused', status, detail: 'refused', reason };
  return new Response(JSON.stringify(status === 200 ? body : problem), { status, headers });
}

beforeEach(() => {
  [sent, answers, disk.tables, disk.deleted] = [[], {}, undefined, 0];
  ends.mockReset();
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
  vi.stubGlobal('indexedDB', {
    deleteDatabase() {
      [disk.tables, disk.deleted] = [undefined, disk.deleted + 1];
      const request: { onsuccess?: () => void } = {};
      queueMicrotask(() => request.onsuccess?.());
      return request;
    },
  });
  vi.stubGlobal('fetch', (url: string, init?: RequestInit) => {
    const line = `${init?.method ?? 'GET'} ${url.replace('/api/v1', '').replace(/\?.*/, '')}`;
    sent.push(line);
    if (init?.body) lastBody = JSON.parse(init.body as string);
    return Promise.resolve().then(() => answerOf(line));
  });
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** A page of `ownerId`, just loaded. */
async function pageOf(ownerId = 'ada', workspaces: WorkspaceInfo[] = [team]) {
  const backend = new ServerBackend('');
  await backend.offline.session(ownerId, workspaces);
  return backend;
}
type Page = Awaited<ReturnType<typeof pageOf>>;

const due = async (page: Page) => (await page.fsrs()).listCards('team', { dueOnly: true });
type Read = (page: Page, held?: boolean) => Promise<unknown>;
const read: Read = async (page, held) => (await page.reader()).item('team', 'a', undefined, held);
const trip: Read = async (at, held) => (await at.trips()).snapshot('team', 't', undefined, held);
const note: Read = async (page, held) => (await page.trips()).note('team', 't', 'n', held);
const wikiPage: Read = (page, held = false) =>
  page.wiki.wikis('team').then(() => page.wiki.page('w', 'p', held));
/** How many copies and changes the browser has, of anybody. */
const held = async () =>
  (await disk.tables?.run(async (tx) => {
    const keys = await Promise.all(COPY_KINDS.map((kind) => tx.copyKeys(kind)));
    return keys.flat().length + (await tx.queue()).length;
  })) ?? 0;

/** A page that has read the article `a`. */
async function articleRead() {
  answers = { [ARTICLE]: article('a') };
  const page = await pageOf();
  await read(page);
  await settle();
  expect(await held()).toBe(1);
  return page;
}

/** A page that has read the deck, and reviewed its card `c` without a connection. */
async function reviewedOffline() {
  answers = { [CARDS]: deckOf([flashcard('c', { reps: 3 }), flashcard('d')]) };
  const page = await pageOf();
  await due(page);
  await settle();
  answers = {};
  await (await page.fsrs()).reviewCard('team', 'c', 'good');
  sent = [];
  return page;
}

describe('without a connection', () => {
  it.each([
    ['a page', 'GET /w/team/wikis/w/pages/p', { id: 'p', reactions: [] }, wikiPage, 'p'],
    ['a trip', 'GET /w/team/trips/t', { container: { id: 't', title: 'Trip' } }, trip, 't'],
    ['its note', 'GET /w/team/trips/t/notes/n', { id: 'n', title: 'Day 1', body: null }, note, 'n'],
    ['an article', ARTICLE, article('a'), read, 'a'],
    ['the cards due', CARDS, deckOf([flashcard('c', { dueAt: 5 })]), due, 'team'],
  ] as [string, string, unknown, Read, string][])(
    'shows the copy of %s and when it was saved',
    async (_, line, body, ask, shown) => {
      const wikis = { 'GET /w/team/wikis': [{ id: 'w', workspaceId: 'team', kind: 'wiki' }] };
      answers = { ...wikis, [line]: body };
      const page = await pageOf();
      const before = await ask(page);
      await settle();
      expect(page.offline.copies.size).toBe(0);
      answers = wikis;
      // Another visit: what was kept outlives the page.
      const later = await pageOf();
      // Of one on the screen already, no copy takes the place.
      if (ask !== due) await expect(ask(later, true)).rejects.toMatchObject({ status: 0 });
      expect(await ask(later)).toEqual(before);
      expect(later.offline.copies.get(shown)).toBeGreaterThan(0);
      answers = { ...wikis, [line]: body };
      await ask(later);
      expect(later.offline.copies.size).toBe(0);
    },
  );

  it('shows no copy of what the server refuses, and lets go of that one alone', async () => {
    const deck = deckOf([flashcard('c')]);
    answers = { [CARDS]: deck, [CARDS.replace('team', 'other')]: deck };
    const page = await pageOf('ada', [team, { ...team, id: 'other' }]);
    await due(page);
    await (await page.fsrs()).listCards('other', { dueOnly: true });
    await settle();
    answers = { [CARDS]: 403 };
    await expect(due(page)).rejects.toMatchObject({ status: 403 });
    await settle();
    expect(await held()).toBe(1);
  });

  it('reviews a card here, and sends the review once', async () => {
    const page = await reviewedOffline();
    const given = { kind: 'fsrs_review', workspaceId: 'team', cardId: 'c', rating: 3, reps: 3 };
    expect(page.offline.waiting).toMatchObject([given]);
    // Reviewed, it is due no more; nor is it once the server lists it as it was.
    expect((await due(page)).cards.map((card) => card.id)).toEqual(['d']);
    answers = {
      [CARDS]: deckOf([flashcard('c', { reps: 3 }), flashcard('d')]),
      [REVIEW]: { card: flashcard('c', { reps: 4 }), log: {} },
    };
    expect((await due(page)).cards.map((card) => card.id)).toEqual(['d']);
    // The connection, the window and the page all tell of it at once.
    await Promise.all([true, false, false].map((back) => page.offline.send(ends, back)));
    await page.offline.send(ends);
    expect(sent.filter((line) => line === REVIEW)).toHaveLength(1);
    expect(page.offline.waiting).toEqual([]);
    expect(page.offline.synced).toBe(1);
  });

  it('sends no review the server has, whose answer was lost, and tries again once it is back', async () => {
    const page = await reviewedOffline();
    const early = page.offline.send(ends).then(() => {
      answers = { [CARDS]: deckOf([flashcard('c', { reps: 4 })]) };
    });
    await Promise.all([early, page.offline.send(ends, true)]);
    expect(sent).toEqual([CARDS, CARDS]);
    expect(page.offline.waiting).toEqual([]);
  });

  /** As many cards as the server lists, due so long after the card reviewed. */
  const listed = (later: number) =>
    Array.from({ length: 500 }, (_, at) => flashcard(String(at), { dueAt: NOW - 1000 + later }));
  it.each([
    ['sends one of a card due after all the server listed', listed(-1), {}, REVIEW, 0],
    ['sends none of a card it would list, were it not reviewed since', listed(1), {}, SOURCE, 0],
    ['says that one of a card deleted meanwhile was given up', [], 404, SOURCE, 1],
  ])('%s', async (_, cards, source, asked, refused) => {
    const page = await reviewedOffline();
    const reviewed = { card: flashcard('c'), log: {} };
    answers = { [CARDS]: deckOf(cards), [REVIEW]: reviewed, [SOURCE]: source };
    await page.offline.send(ends);
    expect(sent).toEqual([CARDS, asked]);
    expect([page.offline.waiting.length, page.offline.refused.length]).toEqual([0, refused]);
    expect(ends).not.toHaveBeenCalled();
  });

  it('keeps that an article was read, and nothing else done to it', async () => {
    const page = await articleRead();
    answers = {};
    const reader = await page.reader();
    expect(await reader.patchItem('team', 'a', { isRead: true })).toMatchObject({ isRead: true });
    await expect(reader.patchItem('team', 'a', { isStarred: true })).rejects.toThrow();
    expect(page.offline.waiting).toMatchObject([{ kind: 'reader_progress', itemId: 'a' }]);
    // Starred once the connection is back, it still waits to be marked as read.
    answers = { 'PATCH /w/team/reader/items/a': article('a').item };
    await reader.patchItem('team', 'a', { isStarred: true });
    await settle();
    expect(page.offline.waiting).toHaveLength(1);
    await page.offline.send(ends);
    expect(page.offline.waiting).toEqual([]);
  });

  const [TRIP, SETTINGS] = ['GET /w/team/trips/t', 'PUT /w/team/trips/t/settings'];
  const tripWith = (exchangeRates: object) => ({ container: {}, settings: { exchangeRates } });
  const ratesOf = (store: TripStore) => store.snapshot?.settings.exchangeRates;
  /** A trip shown from its copy. The server has one rate more: its answer was dropped for a save begun meanwhile. */
  async function tripCopied() {
    answers = { [TRIP]: tripWith({ JPY: 9 }) };
    const page = await pageOf();
    await trip(page);
    await settle();
    answers = { [SETTINGS]: {} };
    const store = new TripStore(page, 'team', 't');
    await store.load();
    await expect(store.setRate('GBP', 1700)).rejects.toMatchObject({ status: 0 });
    answers[TRIP] = tripWith({ JPY: 9, USD: 1350 });
    await Promise.all([store.load(), store.putSettings({ shareHideExpenses: true })]);
    expect([page.offline.copies.size, ratesOf(store)]).toEqual([0, { JPY: 9 }]);
    return store;
  }

  it('gives a trip shown no older copy, and saves a rate over the one saved before', async () => {
    answers = { [TRIP]: tripWith({ JPY: 9 }), [SETTINGS]: {} };
    const page = await pageOf();
    const store = new TripStore(page, 'team', 't');
    await store.load();
    await settle();
    // Saved, and the connection lost before the trip was read again.
    answers = { [SETTINGS]: {} };
    await store.setRate('USD', 1350);
    await settle();
    expect([store.settlementState, page.offline.copies.size]).toEqual(['unread', 0]);
    await store.setRate('EUR', 1500);
    expect(lastBody).toEqual({ exchangeRates: { JPY: 9, USD: 1350, EUR: 1500 } });
  });

  it('saves a rate over those the server has, not over those of a copy', async () => {
    await (await tripCopied()).setRate('EUR', 1500);
    expect(lastBody).toEqual({ exchangeRates: { JPY: 9, USD: 1350, EUR: 1500 } });
  });

  it('saves no rates worked out over a copy, and reads the trip again for the next save', async () => {
    const store = await tripCopied();
    const rebased = { homeCurrency: 'JPY', exchangeRates: { KRW: 0.111111 } };
    await expect(store.putSettings(rebased)).rejects.toMatchObject({ status: 0 });
    expect(lastBody).toEqual({ shareHideExpenses: true });
    expect(ratesOf(store)).toEqual({ JPY: 9, USD: 1350 });
  });
});

describe('what is never kept', () => {
  it.each([
    ['a personal space', { kind: 'personal' }],
    ['a space of an unknown kind', { kind: undefined }],
    ['a workspace that asks for a password', { passwordRequired: true }],
    ['a workspace that asks for its own sign-in', { ssoRequired: true }],
  ] as const)('is anything of %s, and what was kept of it goes', async (_, change) => {
    const page = await articleRead();
    const changed = { ...team, ...change };
    await page.offline.session('ada', [changed, { ...team, id: 'other' }]);
    expect(await held()).toBe(0);
    answers[CARDS] = deckOf([flashcard('c')]);
    await Promise.all([read(page), due(page)]);
    await settle();
    expect(await held()).toBe(0);
  });

  it('is a diary, even of a workspace that may be kept', async () => {
    const page = await pageOf();
    page.enter('team');
    const keep = vi.spyOn(page.offline, 'read');
    answers = { 'GET /w/team/diaries/d/entries/e': { id: 'e', diaryId: 'd' } };
    await page.diary.entry('d', 'e').catch(() => undefined);
    await settle();
    expect(sent).toEqual(['GET /w/team/diaries/d/entries/e']);
    expect(keep).not.toHaveBeenCalled();
    expect(await held()).toBe(0);
  });
});

describe('the wipe', () => {
  it.each([
    ['on signing out', {}, (page: Page) => page.signOut()],
    ['on signing out of a session that was over', 401, (page: Page) => page.signOut()],
    ['on asking to delete the account', {}, (page: Page) => page.requestDeletion('ada', '')],
    ['for another account', {}, (page: Page) => page.offline.session('bob', [team])],
    ['once the cookie is another account’s', {}, (page: Page) => page.offline.send(ends)],
  ])('takes everything %s', async (_, logout, act) => {
    const page = await reviewedOffline();
    answers = { 'POST /logout': logout, 'POST /users/me/deletion': {}, [CARDS]: 412 };
    expect(await held()).toBe(2);
    await act(page).catch(ends);
    expect([await held(), disk.deleted]).toEqual([0, 1]);
    expect(page.offline.waiting).toEqual([]);
  });

  it('takes what is of a workspace lost, and an answer then on its way is not kept', async () => {
    const page = await articleRead();
    const reader = await page.reader();
    const reading = reader.item('team', 'a');
    page.offline.leave(['team']);
    await reading;
    await settle();
    expect(await held()).toBe(0);
  });
});
