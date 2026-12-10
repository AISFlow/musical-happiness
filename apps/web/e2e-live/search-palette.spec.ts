/**
 * The one search on the real server, through its palette (⌘K or Ctrl+K), which its
 * database answers: Korean words written apart find a compound by its morphemes, and
 * the chips keep to the boards or to the wikis; a part of a file's name finds the card
 * that shows it, the file named on the hit, and the chip of the files finds it by the
 * file alone; a card is found the moment it is written, and not once it is deleted.
 * Chromium here and in CI, Safari's engine by `e2e:live:apple`. The workspace is shared
 * with the other tests: each word carries a tag of its own.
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
  type MadeBoard,
  type Person,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US' });

const body = (text: string): object => ({
  type: 'doc',
  content: [{ type: 'paragraph', content: [{ type: 'text', text }] }],
});

async function cardWithBody(
  api: APIRequestContext,
  board: MadeBoard,
  title: string,
  text: string,
): Promise<string> {
  const answer = await api.post(`/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards`, {
    data: { title, properties: {}, body: body(text) },
  });
  expect(answer.ok(), await answer.text()).toBe(true);
  return ((await answer.json()) as Schemas['Card']).id;
}

const dialog = (page: Page) => page.getByTestId('search-dialog');
const field = (page: Page) => page.getByTestId('search-field');
const titles = (page: Page) => dialog(page).locator('[data-search-hit] [data-hit-title]');
const chip = (page: Page, name: string) => dialog(page).getByRole('radio', { name, exact: true });
const tagged = (prefix: string): string => `${prefix}${Date.now().toString(36)}`;

/** Signs `who` in on the page and opens the search by its keys. */
async function openSearch(page: Page, who: Person): Promise<void> {
  await page.goto('/');
  await signInOnPage(page, who);
  await expect(page.getByTestId('open-search')).toBeVisible();
  await page.keyboard.press(await primaryKey(page, 'k'));
  await expect(field(page)).toBeFocused();
}

test('Korean words written apart find a compound, and the chips keep to the boards or the wikis', async ({
  page,
  baseURL,
}) => {
  const errors = watchErrors(page);
  const owner = person('korean-searcher');
  await register(baseURL ?? '', owner);
  const api = await signedIn(baseURL ?? '', owner);
  const tag = tagged('k');
  const board = await makeBoard(api, { title: '고객 지원' });
  const title = `환불 안내 ${tag}`;
  await cardWithBody(api, board, title, '결제 후 칠 일이 지나면 환불규정을 따라 처리합니다');

  await openSearch(page, owner);
  await field(page).fill(`환불 규정 ${tag}`);
  await expect(dialog(page)).toHaveAttribute('data-status', 'found');
  await expect(titles(page)).toHaveText([title]);
  await chip(page, 'Wikis').click();
  await expect(dialog(page)).toHaveAttribute('data-status', 'none');
  await chip(page, 'Boards').click();
  await expect(titles(page)).toHaveText([title]);
  await api.dispose();
  expect(errors).toEqual([]);
});

test('a part of a file’s name finds the card that shows it, and a card is found from when it is written until it is deleted', async ({
  page,
  baseURL,
}) => {
  const errors = watchErrors(page);
  const owner = person('file-searcher');
  await register(baseURL ?? '', owner);
  const api = await signedIn(baseURL ?? '', owner);
  const tag = tagged('f');
  const board = await makeBoard(api, { title: 'Finance' });
  const cardId = await cardWithBody(api, board, 'Ledger notes', 'See what is attached');
  const name = `quarterly-${tag}.pdf`;
  const uploaded = await api.post(
    `/api/v1/w/${board.workspaceId}/containers/${board.boardId}/files`,
    {
      multipart: { file: { name, mimeType: 'application/pdf', buffer: Buffer.from('%PDF-1.4\n') } },
    },
  );
  expect(uploaded.ok(), await uploaded.text()).toBe(true);
  const { fileId } = (await uploaded.json()) as Schemas['UploadedFile'];
  const attached = await api.post(
    `/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards/${cardId}/attachments`,
    { data: { fileId } },
  );
  expect(attached.ok(), await attached.text()).toBe(true);

  await openSearch(page, owner);
  await field(page).fill(`rterly-${tag}`);
  await expect(titles(page)).toHaveText(['Ledger notes']);
  await expect(dialog(page).locator('[data-hit-file]')).toContainText(name);
  await chip(page, 'Files').click();
  await expect(titles(page)).toHaveText(['Ledger notes']);
  await chip(page, 'All').click();

  const word = tagged('numbat');
  const fresh = await cardWithBody(api, board, 'Fresh arrival', `A ${word} came in`);
  await field(page).fill(word);
  await expect(titles(page)).toHaveText(['Fresh arrival']);
  const deleted = await api.post(
    `/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards/batch-delete`,
    { data: { cardIds: [fresh] } },
  );
  expect(deleted.ok(), await deleted.text()).toBe(true);
  await field(page).fill('');
  await field(page).fill(word);
  await expect(dialog(page)).toHaveAttribute('data-status', 'none');
  await expect(titles(page)).toHaveCount(0);
  await api.dispose();
  expect(errors).toEqual([]);
});
