/**
 * Inline `[@citekey]` citations against the real server (Wave 28A): a card's body that
 * cites a key of Alice's private paper and a key that names nothing; resting the
 * pointer on the first opens its preview (title, authors, year, venue, DOI) and one
 * press opens the paper in the library, the second says no paper has the key; Bob, who
 * does not see Alice's private paper, is told nothing of it; and the library's export
 * downloads the paper as `.bib` under its key. And the keyboard alone does as much: the
 * caret in a citation of a body being written opens its preview and Alt+ArrowDown moves
 * into it; in a body only read, Tab reaches the citation and Enter moves into its preview,
 * which is drawn in the card's dialog; Escape gives the focus back where it was. Nothing
 * is shared with the workspace, and the boards made are deleted, so that the specs after
 * this one see the workspace and the library they expect.
 */
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import {
  boardPath,
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

const KEY = 'vaswani2017attention';
const BIB = `@article{${KEY},\n  title = {Attention Is All You Need},\n  author = {Vaswani, Ashish},\n  year = {2017},\n  journal = {NeurIPS},\n  doi = {10.48550/arXiv.1706.03762}\n}\n`;

async function json<T>(api: APIRequestContext, url: string, init?: object): Promise<T> {
  const response = init ? await api.fetch(url, init) : await api.get(url);
  expect(response.ok(), `${url}: ${await response.text()}`).toBe(true);
  return (await response.json()) as T;
}

/** Where on screen the text `needle` of a body is, by its middle. */
async function pointOf(page: Page, needle: string): Promise<{ x: number; y: number }> {
  const handle = await page.waitForFunction((text) => {
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const at = (node.nodeValue ?? '').indexOf(text);
      if (at === -1 || !node.parentElement?.closest('.ProseMirror')) continue;
      const range = document.createRange();
      range.setStart(node, at + 2);
      range.setEnd(node, at + 5);
      const box = range.getBoundingClientRect();
      if (box.width === 0) continue;
      return { x: box.left + box.width / 2, y: box.top + box.height / 2 };
    }
    return null;
  }, needle);
  const point = await handle.jsonValue();
  if (!point) throw new Error(`no ${needle} on screen`);
  return point;
}

/** Deletes a board for good: to the trash, then out of it. */
async function deleteBoard(api: APIRequestContext, workspaceId: string, id: string): Promise<void> {
  expect((await api.delete(`/api/v1/w/${workspaceId}/containers/${id}`)).ok()).toBe(true);
  expect((await api.delete(`/api/v1/w/${workspaceId}/trash/containers/${id}`)).ok()).toBe(true);
}

/** A card of `board` whose body is the one paragraph `text`. */
async function cardCiting(
  api: APIRequestContext,
  board: { workspaceId: string; boardId: string },
  title: string,
  text: string,
): Promise<Schemas['Card']> {
  const url = `/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards`;
  const paragraph = { type: 'paragraph', content: [{ type: 'text', text }] };
  return json<Schemas['Card']>(api, url, {
    method: 'POST',
    data: { title, body: { type: 'doc', content: [paragraph] } },
  });
}

/** Rests the pointer on the citation `[@key…`. */
async function restOn(page: Page, key: string): Promise<void> {
  const { x, y } = await pointOf(page, `[@${key}`);
  await page.mouse.move(x - 4, y);
  await page.mouse.move(x, y);
}

test('a citation previews the paper its key names for the reader and opens it in the library', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const alice = person('alice-cite28a');
  const bob = person('bob-cite28a');
  await register(base, alice);
  await register(base, bob);
  const aliceApi = await signedIn(base, alice);
  const bobApi = await signedIn(base, bob);
  const errors = watchErrors(page);
  let made: { workspaceId: string; boardId: string } | undefined;
  try {
    const workspaces = await json<Schemas['UserWorkspace'][]>(
      aliceApi,
      '/api/v1/users/me/workspaces',
    );
    const ws = workspaces.find((entry) => entry.kind !== 'personal') ?? workspaces[0];
    if (!ws) throw new Error('expected a workspace');
    const wsApi = `/api/v1/w/${ws.id}`;
    const imported = await json<Schemas['ImportBibliographyResponse']>(
      aliceApi,
      `${wsApi}/library/import/bibliography?format=bibtex`,
      { method: 'POST', headers: { 'Content-Type': 'text/plain' }, data: BIB },
    );
    expect(imported.items[0]?.citekey).toBe(KEY);

    const board = await makeBoard(aliceApi, {
      workspaceId: ws.id,
      title: 'Reading notes',
      visibility: 'open',
    });
    made = board;
    const card = await cardCiting(
      aliceApi,
      board,
      'Transformer notes',
      `Attention [@${KEY}, p. 3] and [@nobody2020] here.`,
    );

    // Bob is told nothing of Alice's private paper.
    const forBob = await json<Schemas['CitekeyResolutionResponse']>(
      bobApi,
      `${wsApi}/library/citekeys?keys=${KEY}`,
    );
    expect(forBob.citations).toEqual([{ key: KEY, item: null }]);

    await page.goto(boardPath(board, board.viewId, card.id));
    await signInOnPage(page, alice);
    await expect(page.locator('.ProseMirror').first()).toContainText('[@nobody2020]');

    await restOn(page, KEY);
    const preview = page.getByTestId('citation-preview');
    await expect(preview).toContainText('Attention Is All You Need');
    await expect(preview).toContainText('Vaswani');
    await expect(preview).toContainText('2017');
    await expect(preview).toContainText('10.48550/arXiv.1706.03762');
    await expect(preview).toContainText(`@${KEY}, p. 3`);

    // Escape closes the preview alone: the card it is read in stays open.
    await page.keyboard.press('Escape');
    await expect(preview).toBeHidden();
    await restOn(page, 'nobody2020');
    await expect(page.getByTestId('citation-preview-unknown')).toContainText('nobody2020');
    await expect(page.getByRole('dialog', { name: 'Transformer notes' })).toBeVisible();

    await restOn(page, KEY);
    await page.getByTestId('citation-preview-open').click();
    await expect(page.getByTestId('library-screen')).toBeVisible();
    await expect(page.getByTestId('library-detail-title')).toHaveText('Attention Is All You Need');
    await expect(page.getByTestId('library-citation')).toHaveText(`[@${KEY}]`);
    await expect(page.getByTestId('library-copy-citation')).toBeVisible();

    const downloading = page.waitForEvent('download');
    await page.getByTestId('library-export-item').click();
    const download = await downloading;
    expect(download.suggestedFilename()).toBe(`${KEY}.bib`);
    const path = await download.path();
    const { readFile } = await import('node:fs/promises');
    const text = await readFile(path, 'utf8');
    expect(text).toContain(`@article{${KEY},`);
    expect(text).toContain('title = {Attention Is All You Need}');
    expect(errors).toEqual([]);
  } finally {
    if (made) await deleteBoard(aliceApi, made.workspaceId, made.boardId);
    await aliceApi.dispose();
    await bobApi.dispose();
  }
});

/** Whether the focus is on a citation drawn as a place of its own. */
const onCitation = (page: Page): Promise<boolean> =>
  page.evaluate(() => document.activeElement?.hasAttribute('data-citation') ?? false);

test('the keyboard alone opens a citation, moves into its preview and back, and opens the paper', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const alice = person('alice-keys28a');
  const bob = person('bob-keys28a');
  await register(base, alice);
  await register(base, bob);
  const aliceApi = await signedIn(base, alice);
  const bobApi = await signedIn(base, bob);
  const errors = watchErrors(page);
  const made: { api: APIRequestContext; board: { workspaceId: string; boardId: string } }[] = [];
  try {
    const workspaces = await json<Schemas['UserWorkspace'][]>(
      aliceApi,
      '/api/v1/users/me/workspaces',
    );
    const ws = workspaces.find((entry) => entry.kind !== 'personal') ?? workspaces[0];
    if (!ws) throw new Error('expected a workspace');
    await json<Schemas['ImportBibliographyResponse']>(
      aliceApi,
      `/api/v1/w/${ws.id}/library/import/bibliography?format=bibtex`,
      { method: 'POST', headers: { 'Content-Type': 'text/plain' }, data: BIB },
    );
    const hers = await makeBoard(aliceApi, { workspaceId: ws.id, title: 'Keyed notes' });
    made.push({ api: aliceApi, board: hers });
    const written = await cardCiting(aliceApi, hers, 'Written notes', `Attention [@${KEY}] here.`);
    // Bob's board, which Alice only reads: the paper is hers, so the key names it for her.
    const his = await makeBoard(bobApi, {
      workspaceId: ws.id,
      title: 'Read notes',
      members: [{ who: alice, role: 'viewer' }],
    });
    made.push({ api: bobApi, board: his });
    const read = await cardCiting(bobApi, his, 'Read-only notes', `As shown [@${KEY}, p. 3].`);

    // A body Alice writes: the caret in the citation opens it, Alt+ArrowDown moves in.
    await page.goto(boardPath(hers, hers.viewId, written.id));
    await signInOnPage(page, alice);
    const editor = page.locator('.ProseMirror[contenteditable="true"]').first();
    await expect(editor).toContainText(`[@${KEY}]`);
    await editor.focus();
    // The paragraph is one line: Home is its start in every engine.
    await page.keyboard.press('Home');
    const into = 'Attention [@v'.length;
    for (let moved = 0; moved < into; moved += 1) await page.keyboard.press('ArrowRight');
    const preview = page.getByTestId('citation-preview');
    await expect(preview).toContainText('Attention Is All You Need');
    await page.keyboard.press('Alt+ArrowDown');
    await expect(page.getByTestId('citation-preview-open')).toBeFocused();
    // Escape closes it alone and gives the focus back to the caret it was opened at.
    await page.keyboard.press('Escape');
    await expect(preview).toBeHidden();
    await expect(editor).toBeFocused();
    await expect(page.getByRole('dialog', { name: 'Written notes' })).toBeVisible();

    // A body Alice only reads: Tab reaches the citation, Enter moves into its preview.
    await page.goto(boardPath(his, his.viewId, read.id));
    const card = page.getByRole('dialog', { name: 'Read-only notes' });
    await expect(card.locator('[data-citation]')).toHaveText(`[@${KEY}, p. 3]`);
    for (let presses = 0; presses < 80 && !(await onCitation(page)); presses += 1) {
      await page.keyboard.press('Tab');
    }
    await expect(card.locator('[data-citation]')).toBeFocused();
    await page.keyboard.press('Enter');
    // Drawn in the card's dialog, whose hold on the focus keeps it.
    await expect(card.getByTestId('citation-preview')).toContainText(`@${KEY}, p. 3`);
    await expect(card.getByTestId('citation-preview-open')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(preview).toBeHidden();
    await expect(card.locator('[data-citation]')).toBeFocused();
    await expect(card).toBeVisible();
    await page.keyboard.press('Enter');
    await expect(card.getByTestId('citation-preview-open')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.getByTestId('library-screen')).toBeVisible();
    await expect(page.getByTestId('library-detail-title')).toHaveText('Attention Is All You Need');
    expect(errors).toEqual([]);
  } finally {
    for (const { api, board } of made) await deleteBoard(api, board.workspaceId, board.boardId);
    await aliceApi.dispose();
    await bobApi.dispose();
  }
});
