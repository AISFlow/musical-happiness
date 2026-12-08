/**
 * A vault's ways in a wiki on the real server, at the four sizes of a screen
 * (390×844, 1280×800, 1920×1080, 2560×1440): a page's front matter under its
 * title and written there; the texts that mention it without linking it,
 * one linked; a question of the notes drawn with the pages it finds; a link
 * by title typed in an open page, made a page when pressed while the editor
 * is open, the text typed after it kept; a canvas saved as a `.canvas` file
 * and one brought in. Then the wiki saved as a vault and brought in again,
 * and the words in Korean.
 */
import { readFile } from 'node:fs/promises';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import {
  boardPath,
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  type Schemas,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

interface Stored {
  type: string;
  text?: string;
  attrs?: Record<string, unknown>;
  content?: Stored[];
}

const texts = (node: Stored | null | undefined): string =>
  !node ? '' : (node.text ?? '') + (node.content ?? []).map(texts).join('');

const references = (node: Stored | null | undefined): string[] =>
  !node
    ? []
    : [
        ...(node.type === 'reference' ? [String(node.attrs?.id)] : []),
        ...(node.content ?? []).flatMap(references),
      ];

const paragraphs = (...lines: string[]): Stored => ({
  type: 'doc',
  content: lines.map((text) => ({ type: 'paragraph', content: [{ type: 'text', text }] })),
});

/** A wiki of four pages, one with front matter, and a board with a canvas. */
async function aVault(api: APIRequestContext) {
  const board = await makeBoard(api, { title: 'Plans', cards: [{ title: 'On the canvas' }] });
  const inWorkspace = `/api/v1/w/${board.workspaceId}`;
  const { view: canvas } = (await (
    await api.post(`${inWorkspace}/boards/${board.boardId}/views`, {
      data: { title: 'Canvas', viewType: 'canvas' },
    })
  ).json()) as Schemas['BoardViewWrite'];
  const wiki = (await (
    await api.post(`${inWorkspace}/wikis`, { data: { title: 'Handbook', visibility: 'private' } })
  ).json()) as Schemas['Container'];
  const pages = `${inWorkspace}/wikis/${wiki.id}/pages`;
  const page = async (title: string, body?: Stored): Promise<string> => {
    const made = (await (await api.post(pages, { data: { title } })).json()) as Schemas['Page'];
    if (body) {
      const written = await api.patch(`${pages}/${made.id}`, {
        data: { body, readAt: made.updatedAt },
      });
      expect(written.ok()).toBe(true);
    }
    return made.id;
  };
  const road = await page('Road plan');
  const put = await api.put(`${pages}/${road}/properties`, {
    data: {
      aliases: ['Roads'],
      tags: ['project/road'],
      properties: [{ key: 'status', type: 'select', value: 'doing' }],
    },
  });
  expect(put.ok()).toBe(true);
  const log = await page('Log', paragraphs('The road plan slipped a week.'));
  const index = await page('Index', {
    type: 'doc',
    content: [
      { type: 'paragraph', content: [{ type: 'text', text: 'Start' }] },
      {
        type: 'codeBlock',
        attrs: { language: 'notes-query' },
        content: [{ type: 'text', text: '{"tagPrefix": "project"}' }],
      },
    ],
  });
  const pathOf = (id: string) => `/w/${board.workspaceId}/wikis/${wiki.id}/${id}`;
  const bodyOf = async (id: string): Promise<Stored | null> =>
    ((await (await api.get(`${pages}/${id}`)).json()) as { body: Stored | null }).body;
  return { board, canvas, wiki, road, log, index, pathOf, bodyOf, pages };
}

/** Whether the page is no wider than the screen. */
const fits = (page: Page): Promise<boolean> =>
  page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1);

const SIZES = [
  { width: 390, height: 844 },
  { width: 1280, height: 800 },
  { width: 1920, height: 1080 },
  { width: 2560, height: 1440 },
];

for (const size of SIZES) {
  test.describe(`at ${size.width}×${size.height}`, () => {
    test.use({ viewport: size });

    test('front matter, unlinked mentions, a note query, a link by title and a canvas', async ({
      page,
      baseURL,
    }) => {
      const base = baseURL ?? '';
      const owner = person(`vault${size.width}`);
      await register(base, owner);
      const api = await signedIn(base, owner);
      const vault = await aVault(api);
      const errors = watchErrors(page);
      const failures: string[] = [];
      page.on('response', (answer) => {
        if (answer.status() === 409 || answer.status() >= 500) {
          failures.push(`${answer.status()} ${answer.url()}`);
        }
      });

      // The front matter, under the title.
      await page.goto(vault.pathOf(vault.road));
      await signInOnPage(page, owner);
      const front = page.getByTestId('page-properties');
      await expect(front.locator('[data-tag="project/road"]')).toBeVisible();
      await expect(front.getByTestId('page-aliases')).toContainText('Roads');
      await expect(front.locator('[data-property="status"]')).toContainText('doing');
      expect(await fits(page)).toBe(true);

      // A text that names it without a link, linked from here.
      const mentions = page.getByTestId('unlinked-mentions');
      await mentions.getByRole('button', { name: /Unlinked mentions/ }).click();
      const mention = mentions.locator(`[data-mention="${vault.log}"]`);
      await expect(mention).toContainText('slipped');
      await mention.getByRole('button', { name: 'Link' }).click();
      await expect(mention).toHaveCount(0);
      await expect(page.getByTestId('card-backlinks').getByRole('link')).toHaveText(['Log']);
      await expect
        .poll(async () => references(await vault.bodyOf(vault.log)), { timeout: 15_000 })
        .toEqual([vault.road]);
      expect(await fits(page)).toBe(true);

      // The question of the notes, drawn with the page it finds.
      await page.goto(vault.pathOf(vault.index));
      const body = page.getByTestId('page-body');
      await expect(body).toHaveAttribute('data-editor', 'ready');
      const query = body.getByTestId('note-query');
      await expect(query.locator(`[data-note="${vault.road}"]`)).toContainText('Road plan');
      await expect(query.locator(`[data-note="${vault.road}"]`)).toContainText('doing');
      expect(await fits(page)).toBe(true);

      // Its fields, for the one who writes the page, write the block anew.
      const tag = query.getByTestId('note-query-tag');
      await tag.fill('project/road');
      await tag.press('Tab');
      await expect
        .poll(async () => texts(await vault.bodyOf(vault.index)), { timeout: 15_000 })
        .toContain('"tagPrefix": "project/road"');

      // Another name of a page is offered as such, and no link that waits for a page.
      await body.locator('[contenteditable] p').first().click();
      await page.keyboard.press('End');
      await page.keyboard.type(' [[Roads');
      const offered = page.locator('[data-suggestions="reference"]').getByRole('option');
      await expect(offered.filter({ hasText: 'Roads → Road plan' })).toHaveCount(1);
      await expect(offered.filter({ hasText: 'before its page exists' })).toHaveCount(0);
      for (const _ of ' [[Roads') await page.keyboard.press('Backspace');

      // A link by title typed in the open page, made a page while it is open.
      await page.keyboard.type(' see [[Fresh idea');
      const waiting = page
        .locator('[data-suggestions="reference"]')
        .getByRole('option', { name: 'Link [[Fresh idea]] before its page exists' });
      await expect(waiting).toHaveCount(1);
      await page.keyboard.press('Enter');
      await page.keyboard.type('and more');
      const stub = body.locator('.doc-stub-link');
      await expect(stub).toHaveText('[[Fresh idea]]');
      await expect
        .poll(async () => texts(await vault.bodyOf(vault.index)), { timeout: 15_000 })
        .toContain('[[Fresh idea]] and more');
      await stub.click();
      await expect(page).not.toHaveURL(new RegExp(`${vault.index}$`));
      const fresh = page.url().split('/').pop() ?? '';
      await expect
        .poll(async () => references(await vault.bodyOf(vault.index)), { timeout: 15_000 })
        .toEqual([fresh]);
      const kept = texts(await vault.bodyOf(vault.index));
      expect(kept).toContain('and more');
      expect(kept).not.toContain('[[Fresh idea]]');
      await page.goto(vault.pathOf(vault.index));
      await expect(body.locator('[data-reference]')).toHaveText('Fresh idea');
      await expect(body).toContainText('and more');

      // The canvas, saved and brought in.
      await page.goto(boardPath(vault.board, vault.canvas.id));
      const tools = page.getByTestId('canvas-toolbar');
      const saving = page.waitForEvent('download');
      await tools.getByTestId('canvas-export').click();
      const saved = await saving;
      expect(saved.suggestedFilename()).toMatch(/\.canvas$/);
      await tools.getByTestId('canvas-import-file').setInputFiles({
        name: 'brought.canvas',
        mimeType: 'application/json',
        buffer: Buffer.from(
          JSON.stringify({
            nodes: [
              { id: 'n1', type: 'text', text: 'From a canvas', x: 0, y: 0, width: 240, height: 80 },
            ],
            edges: [],
          }),
        ),
      });
      await expect(tools.getByTestId('canvas-file-said')).toContainText('Brought in: 1 cards');
      await expect(page.getByText('From a canvas').first()).toBeVisible();
      expect(await fits(page)).toBe(true);

      expect(failures).toEqual([]);
      expect(errors).toEqual([]);
      await api.dispose();
    });
  });
}

test('a wiki saved as a vault and brought in again, and the words in Korean', async ({
  page,
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('vaulter');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const vault = await aVault(api);
  const errors = watchErrors(page);
  await page.goto(vault.pathOf(vault.road));
  await signInOnPage(page, owner);
  await expect(page.getByTestId('page-properties')).toBeVisible();

  await page.getByTestId('wiki-menu').click();
  const saving = page.waitForEvent('download');
  await page.locator('[data-action="export-vault"]').click();
  const saved = await saving;
  expect(saved.suggestedFilename()).toMatch(/\.zip$/);
  // Under the name it was saved as: the server takes a vault by its `.zip`.
  const zip = {
    name: saved.suggestedFilename(),
    mimeType: 'application/zip',
    buffer: await readFile(await saved.path()),
  };

  const inWorkspace = `/api/v1/w/${vault.board.workspaceId}`;
  const wikiCount = async (): Promise<number> =>
    ((await (await api.get(`${inWorkspace}/wikis`)).json()) as Schemas['Container'][]).length;
  const before = await wikiCount();
  await page.getByTestId('wiki-menu').click();
  const choosing = page.waitForEvent('filechooser');
  await page.locator('[data-action="import-vault"]').click();
  await (await choosing).setFiles(zip);
  await expect.poll(wikiCount, { timeout: 30_000 }).toBe(before + 1);
  expect(errors).toEqual([]);

  // The same account in Korean, 390 pixels wide.
  const context = await browser.newContext({
    locale: 'ko-KR',
    viewport: { width: 390, height: 844 },
    storageState: await page.context().storageState(),
  });
  const korean = await context.newPage();
  const koreanErrors = watchErrors(korean);
  await korean.goto(vault.pathOf(vault.road));
  await expect(korean.locator('html')).toHaveAttribute('lang', 'ko');
  await expect(korean.getByTestId('page-properties')).toContainText('별칭');
  const mentions = korean.getByTestId('unlinked-mentions');
  await mentions.getByRole('button', { name: /연결되지 않은 언급/ }).click();
  // The log names the plan, and so does its copy that came in with the vault.
  await expect(mentions.getByRole('button', { name: '링크로 연결' }).first()).toBeVisible();
  await korean.goto(vault.pathOf(vault.index));
  const body = korean.getByTestId('page-body');
  await expect(body).toHaveAttribute('data-editor', 'ready');
  await body.locator('[contenteditable] p').first().click();
  await korean.keyboard.press('End');
  await korean.keyboard.type(' [[새 문서');
  await expect(
    korean
      .locator('[data-suggestions="reference"]')
      .getByRole('option', { name: '[[새 문서]] 미생성 링크로 걸기' }),
  ).toHaveCount(1);
  await korean.keyboard.press('Escape');
  expect(koreanErrors).toEqual([]);
  await context.close();
  await api.dispose();
});
