/**
 * The connection drops in a page that is open: another page of the wiki and the flashcards
 * due come from the copies kept on the browser, the reviews given meanwhile wait, and the
 * server has each of them once it is back. Nothing of a personal space is ever in the
 * browser's database, and signing out deletes it.
 */
import { expect, test, type Page } from '@playwright/test';

import { person, register, signedIn, signInOnPage, watchErrors, type Schemas } from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

/** The keys of `store` in the browser's database, without their owner; undefined where there is none. */
const kept = (page: Page, store: string) =>
  page.evaluate(async (name) => {
    const all = await indexedDB.databases();
    if (!all.some((one) => one.name === 'fvoci-offline-v1')) return undefined;
    const answered = <T>(request: IDBRequest<T>) =>
      new Promise<T>((resolve) => {
        request.onsuccess = () => {
          resolve(request.result);
        };
      });
    const database = await answered(indexedDB.open('fvoci-offline-v1'));
    const keys = await answered(database.transaction(name).objectStore(name).getAllKeys());
    database.close();
    return keys.map((key) => (Array.isArray(key) ? key.slice(1).map(String).join('/') : 'waits'));
  }, store);

test('pages and flashcards go on without a connection, and the reviews arrive once', async ({
  page,
  context,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const learner = person('offline');
  await register(base, learner);
  const api = await signedIn(base, learner);
  const errors = watchErrors(page);
  const post = async <T>(path: string, data: object): Promise<T> => {
    const answer = await api.post(`/api/v1/w/${path}`, { data });
    expect(answer.ok(), await answer.text()).toBe(true);
    return (await answer.json()) as T;
  };
  const mine = await api.get('/api/v1/users/me/workspaces');
  const workspaces = (await mine.json()) as Schemas['UserWorkspace'][];
  const team = workspaces.find((one) => one.kind === 'shared')?.id ?? '';
  const own = workspaces.find((one) => one.kind === 'personal')?.id ?? '';
  const makeWiki = async (workspaceId: string, titles: string[]) => {
    const wiki = await post<Schemas['Container']>(`${workspaceId}/wikis`, {
      title: 'Field notes',
      visibility: 'private',
    });
    const pages = [];
    for (const title of titles) {
      pages.push(await post<Schemas['Page']>(`${workspaceId}/wikis/${wiki.id}/pages`, { title }));
    }
    return { path: `/w/${workspaceId}/wikis/${wiki.id}`, id: wiki.id, pages };
  };

  try {
    const [notes, secret] = [await makeWiki(team, ['One', 'Two']), await makeWiki(own, ['Mine'])];
    for (const front of ['First', 'Second']) {
      await post(`${team}/learning/fsrs/cards`, { cardKind: 'qa', front, back: 'Answer' });
    }
    const [one, two] = notes.pages.map((each) => each.id);

    await page.goto(`${secret.path}/${secret.pages[0]?.id ?? ''}`);
    await signInOnPage(page, learner);
    await expect(page.getByTestId('wiki-screen')).toBeVisible();
    for (const id of [two, one]) {
      await page.goto(`${notes.path}/${id ?? ''}`);
      const copy = `${team}/${notes.id}/${id ?? ''}`;
      await expect.poll(async () => await kept(page, 'wikiPages')).toContain(copy);
    }

    // Not the page of the personal space, read before them.
    expect(await kept(page, 'wikiPages')).toHaveLength(2);
    await context.setOffline(true);
    await page.getByRole('link', { name: 'Two' }).first().click();
    await expect(page.getByTestId('offline-cached-notice')).toContainText('Offline copy (saved at');
    await context.setOffline(false);
    await expect(page.getByTestId('offline-cached-notice')).toHaveCount(0);

    await page.goto(`/w/${team}/learning/reviews/today`);
    const deck = page.getByTestId('fsrs-deck-panel');
    await expect(deck.getByTestId('fsrs-card-item')).toHaveCount(2);
    await expect.poll(async () => await kept(page, 'fsrsDecks')).toEqual([team]);
    await context.setOffline(true);
    await deck.getByTestId('fsrs-start-review').click();
    for (const waiting of ['1 review to send', '2 reviews to send']) {
      await page.getByTestId('fsrs-reveal-button').click();
      await page.getByTestId('fsrs-rate-good').click();
      await expect(page.getByTestId('fsrs-offline-waiting')).toContainText(waiting);
    }
    expect(await kept(page, 'pendingOps')).toEqual(['waits', 'waits']);

    await context.setOffline(false);
    await expect(page.getByTestId('fsrs-offline-waiting')).toHaveCount(0);
    const listed = await api.get(`/api/v1/w/${team}/learning/fsrs/cards`);
    const { cards } = (await listed.json()) as Schemas['FsrsCardList'];
    expect(cards.map((card) => card.reps)).toEqual([1, 1]);

    await page.getByTestId('open-settings').click();
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Sign out' }).click();
    await expect(page.getByTestId('sign-in-form')).toBeVisible();
    expect(await kept(page, 'wikiPages')).toBeUndefined();
    expect(errors).toEqual([]);
  } finally {
    await api.dispose();
  }
});
