/**
 * The search of what cards say, on the real server, which searches its database: a
 * card is found by a word of its body and opened from the dialog; another person's
 * private board and a card template are not found; a page of a wiki is found by a word
 * of its body and opened over its wiki; a search the server could not answer (503) is
 * said so, and searched again on the reader's word.
 */
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { primaryKey } from '../e2e/keyboard.support.ts';

import {
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US' });

const body = (text: string): object => ({
  type: 'doc',
  content: [{ type: 'paragraph', content: [{ type: 'text', text }] }],
});

/** Makes a card with a body on a board, a template of the board where asked. */
async function cardWithBody(
  api: APIRequestContext,
  board: { workspaceId: string; boardId: string },
  title: string,
  text: string,
  isTemplate = false,
): Promise<string> {
  const answer = await api.post(`/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards`, {
    data: { title, properties: {}, body: body(text), isTemplate },
  });
  expect(answer.ok(), await answer.text()).toBe(true);
  return ((await answer.json()) as Schemas['Card']).id;
}

/** What the server finds for `words`, by identifier. */
async function foundBy(api: APIRequestContext, workspaceId: string, words: string) {
  const answer = await api.get(`/api/v1/w/${workspaceId}/search`, { params: { q: words } });
  expect(answer.ok(), await answer.text()).toBe(true);
  return ((await answer.json()) as Schemas['SearchHit'][]).map((hit) => hit.id).sort();
}

const dialog = (page: Page) => page.getByTestId('search-dialog');

test('a card is found by a word of its body and opened; what the reader cannot read is not found', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const errors = watchErrors(page);
  const owner = person('searcher');
  const stranger = person('stranger');
  for (const who of [owner, stranger]) await register(base, who);
  const api = await signedIn(base, owner);
  const theirs = await signedIn(base, stranger);
  const word = `quokka${Date.now().toString(36)}`;
  const board = await makeBoard(api, { title: 'Field notes' });
  // The template first: the server sends what was written in the order it was written,
  // so by the time the card is found the template has been looked at.
  await cardWithBody(api, board, 'Survey template', `A ${word} form`, true);
  const card = await cardWithBody(api, board, 'Island survey', `The ${word} count is up`);
  const other = await makeBoard(theirs, { title: 'Private notes' });
  const strangers = await cardWithBody(theirs, other, 'Their survey', `Their ${word} too`);

  // Each finds their own card, and neither a template nor what is not theirs.
  await expect.poll(() => foundBy(theirs, other.workspaceId, word)).toEqual([strangers]);
  await expect.poll(() => foundBy(api, board.workspaceId, word)).toEqual([card]);

  await page.goto('/');
  await signInOnPage(page, owner);
  // The keys open the search once the server is known to have one: the button says so.
  await expect(page.getByTestId('open-search')).toBeVisible();
  await page.keyboard.press(await primaryKey(page, 'k'));
  await page.getByTestId('search-field').fill(word);
  await expect(dialog(page)).toHaveAttribute('data-status', 'found');
  const hits = dialog(page).getByRole('option');
  await expect(hits).toHaveCount(1);
  await expect(hits.first().locator('[data-hit-title]')).toHaveText('Island survey');
  await expect(hits.first().locator('[data-hit-container]')).toHaveText('Field notes');
  await expect(hits.first().locator('mark')).toHaveText(word);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('card-dialog')).toBeVisible();
  await expect(page.getByTestId('card-dialog')).toContainText('Island survey');
  await expect(page).toHaveURL(new RegExp(`/boards/${board.boardId}/${board.viewId}/${card}$`));
  await api.dispose();
  await theirs.dispose();
  expect(errors).toEqual([]);
});

test('a page of a wiki is found by a word of its body and opened over its wiki', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const errors = watchErrors(page);
  const owner = person('page-searcher');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const word = `puffin${Date.now().toString(36)}`;
  const board = await makeBoard(api, { title: 'Coast' });
  const { workspaceId } = board;
  const inWorkspace = `/api/v1/w/${workspaceId}`;
  const made = await api.post(`${inWorkspace}/wikis`, {
    data: { title: 'Lighthouse handbook', visibility: 'private' },
  });
  expect(made.ok(), await made.text()).toBe(true);
  const wiki = (await made.json()) as Schemas['Container'];
  const written = await api.post(`${inWorkspace}/wikis/${wiki.id}/pages`, {
    data: { title: 'Counting puffins' },
  });
  expect(written.ok(), await written.text()).toBe(true);
  const { id: pageId, updatedAt } = (await written.json()) as Schemas['Page'];
  // A body is sent with when the page it replaces was read.
  const bodied = await api.patch(`${inWorkspace}/wikis/${wiki.id}/pages/${pageId}`, {
    data: { body: body(`The ${word} colony grew`), readAt: updatedAt },
  });
  expect(bodied.ok(), await bodied.text()).toBe(true);
  await expect.poll(() => foundBy(api, workspaceId, word)).toEqual([pageId]);

  await page.goto('/');
  await signInOnPage(page, owner);
  // From the board, not the wiki: the page is gone to over its wiki.
  await page.goto(`/w/${workspaceId}/boards/${board.boardId}`);
  await expect(page).toHaveURL(new RegExp(`/boards/${board.boardId}/${board.viewId}$`));
  await expect(page.getByTestId('open-search')).toBeVisible();
  await page.keyboard.press(await primaryKey(page, 'k'));
  await page.getByTestId('search-field').fill(word);
  await expect(dialog(page)).toHaveAttribute('data-status', 'found');
  const hits = dialog(page).getByRole('option');
  await expect(hits).toHaveCount(1);
  await expect(hits.first()).toHaveAttribute('data-kind', 'page');
  await expect(hits.first().locator('[data-hit-container]')).toHaveText('Lighthouse handbook');
  await expect(hits.first().locator('mark')).toHaveText(word);
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(`/w/${workspaceId}/wikis/${wiki.id}/${pageId}`);
  await expect(page.getByTestId('page-title')).toHaveValue('Counting puffins');
  await api.dispose();
  expect(errors).toEqual([]);
});

test('a search the server could not answer is said so, and searched again', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const errors = watchErrors(page);
  const owner = person('down-searcher');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const word = `wallaby${Date.now().toString(36)}`;
  const board = await makeBoard(api, { title: 'Outages' });
  const card = await cardWithBody(api, board, 'Postmortem', `The ${word} incident`);
  expect(await foundBy(api, board.workspaceId, word)).toEqual([card]);

  await page.goto('/');
  await signInOnPage(page, owner);
  await page.getByTestId('open-search').click();
  // The server's answer to a search the database did not finish in its time.
  const unavailable = '**/api/v1/w/*/search?*';
  await page.route(unavailable, (route) =>
    route.fulfill({
      status: 503,
      contentType: 'application/problem+json',
      body: JSON.stringify({
        type: '/problems/search-unavailable',
        title: 'Search unavailable',
        status: 503,
        reason: 'search_unavailable',
        detail: 'the search is not available for now',
      }),
    }),
  );
  await page.getByTestId('search-field').fill(word);
  await expect(dialog(page)).toHaveAttribute('data-status', 'unavailable');
  await expect(dialog(page)).toContainText('Search is not available right now.');
  await page.unroute(unavailable);
  await page.getByTestId('search-retry').click();
  await expect(dialog(page)).toHaveAttribute('data-status', 'found');
  await expect(dialog(page).getByRole('option')).toHaveCount(1);
  await api.dispose();
  expect(errors).toEqual([]);
});
