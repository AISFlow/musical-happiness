/**
 * Inline `[@citekey]` citations against the real server (Wave 28A): a card's body that
 * cites a key of Alice's private paper and a key that names nothing; resting the
 * pointer on the first opens its preview (title, authors, year, venue, DOI) and one
 * press opens the paper in the library, the second says no paper has the key; Bob, who
 * does not see Alice's private paper, is told nothing of it; and the library's export
 * downloads the paper as `.bib` under its key. Nothing is shared with the workspace, so
 * the specs after this one see the library they expect.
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
    const card = await json<Schemas['Card']>(aliceApi, `${wsApi}/boards/${board.boardId}/cards`, {
      method: 'POST',
      data: {
        title: 'Transformer notes',
        body: {
          type: 'doc',
          content: [
            {
              type: 'paragraph',
              content: [
                { type: 'text', text: `Attention [@${KEY}, p. 3] and [@nobody2020] here.` },
              ],
            },
          ],
        },
      },
    });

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
    await aliceApi.dispose();
    await bobApi.dispose();
  }
});
