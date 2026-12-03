/**
 * What the document studio does not lose, and what it does not open:
 *
 * - a session that ends (401) keeps the draft, to be offered back; drafts of
 *   anyone else go once a reader is signed in;
 * - Back takes away one thing at a time, the top first (a question, the
 *   picker), and asks again; in a diary, where no draft is kept, "Open the
 *   newest version" and the panel's link ask first;
 * - a save over a newer version leaves no file behind, pressed again or not;
 * - a draft offered back is kept as it was until it is answered;
 * - a closed last tab is not kept for the browser tab;
 * - fields a finger types in are 16px at least, at any zoom; a wide table
 *   scrolls in its box; a long document opens at once;
 * - where Hangul documents are switched off (`?hwp=0`), the studio neither
 *   offers nor opens one, and offers it as a download.
 *
 * The preview's data live in the page; another writer is the same backend.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import { hangulDocument, wordDocument, wordDocumentOf } from '../tests/support/studio-files.ts';

import { ON_A_DAY, switchTo } from './diary.support.ts';
import { attach, openCard, viewer } from './file-viewer.support.ts';
import { openApp, showSidebar, sidebar } from './shell.support.ts';
import { goInside } from './wiki.support.ts';

const DRAFTS = 'fvoci:studio-draft:';
const TYPED = '# Journal\n\nTyped and not saved.\n';

const studio = (page: Page): Locator => page.getByTestId('document-studio');
const asked = (page: Page): Locator => page.getByRole('alertdialog');
const fields = (page: Page): Locator => page.locator('textarea[data-studio-block]');

interface Dev {
  backend: {
    userId: string;
    workspaces(): Promise<{ id: string }[]>;
    boards(workspaceId: string): Promise<{ id: string; title: string }[]>;
    upload(containerId: string, file: File): Promise<{ fileId: string }>;
    card(boardId: string, cardId: string): Promise<unknown>;
    failNext(method: string, error: unknown): void;
    fileVersions: {
      add(containerId: string, fileId: string, base: number, upload: unknown): Promise<unknown>;
      listFiles(containerId: string): Promise<{ name: string }[]>;
    };
  };
}

/** The reader, the workspace and the board of tasks of the preview, the app on that board. */
async function boot(page: Page, search = ''): Promise<{ workspaceId: string; boardId: string }> {
  await page.goto(`/${search}`);
  await expect(page.getByTestId('board-page')).toBeVisible();
  return page.evaluate(async () => {
    const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
    const [workspace] = await backend.workspaces();
    const boards = await backend.boards(workspace?.id ?? '');
    const board = boards.find((each) => each.title.startsWith('Project schedule'));
    return { workspaceId: workspace?.id ?? '', boardId: board?.id ?? '' };
  });
}

/** Puts a file in a container through the preview's backend; its identifier. */
function upload(page: Page, containerId: string, name: string, bytes: Uint8Array | string) {
  const data = typeof bytes === 'string' ? [...new TextEncoder().encode(bytes)] : [...bytes];
  return page.evaluate(
    async ({ containerId, name, data }) => {
      const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
      const { fileId } = await backend.upload(containerId, new File([new Uint8Array(data)], name));
      return fileId;
    },
    { containerId, name, data },
  );
}

/** Another writer saves a version of the file over version 1. */
function writeOver(page: Page, containerId: string, fileId: string, name: string, text: string) {
  return page.evaluate(
    async ({ containerId, fileId, name, text }) => {
      const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
      const uploaded = await backend.upload(containerId, new File([text], name));
      await backend.fileVersions.add(containerId, fileId, 1, uploaded);
    },
    { containerId, fileId, name, text },
  );
}

const studioPath = (workspaceId: string, containerId: string, fileId: string): string =>
  `/w/${workspaceId}/containers/${containerId}/files/${fileId}/studio`;

async function openStudio(page: Page, path: string): Promise<void> {
  await goInside(page, path);
  await expect(studio(page)).toHaveAttribute('data-status', 'ready');
}

const studioKeys = (page: Page, storage: 'localStorage' | 'sessionStorage'): Promise<string[]> =>
  page.evaluate(
    (storage) => Object.keys(window[storage]).filter((key) => key.startsWith('fvoci:studio-')),
    storage,
  );

/** A text file of the reader's diary open in the studio, changed: no draft is kept of it. */
async function changedInDiary(
  page: Page,
): Promise<{ workspaceId: string; diaryId: string; fileId: string }> {
  await openApp(page);
  await switchTo(page, 'My space');
  await showSidebar(page);
  await sidebar(page).getByTestId('open-diary').click();
  await expect(page).toHaveURL(ON_A_DAY);
  const [, diaryId = ''] = ON_A_DAY.exec(page.url()) ?? [];
  const workspaceId = new URL(page.url()).pathname.split('/')[2] ?? '';
  const fileId = await upload(page, diaryId, 'journal.md', '# Journal\n\nfirst\n');
  await openStudio(page, studioPath(workspaceId, diaryId, fileId));
  await expect(page.getByTestId('studio-no-drafts')).toBeVisible();
  await page.getByTestId('studio-mode-edit').click();
  await page.getByTestId('studio-text-field').fill(TYPED);
  await expect(page.getByTestId('studio-tab').first()).toHaveAttribute('data-dirty', 'true');
  return { workspaceId, diaryId, fileId };
}

/** The dialogs open over the page. */
const openDialogs = (page: Page): Promise<number> =>
  page.locator('[role="dialog"]:visible, [role="alertdialog"]:visible').count();

test.describe('document studio: what is kept', () => {
  test('a session that ends at Save keeps the draft; drafts of anyone else go', async ({
    page,
  }) => {
    const { workspaceId, boardId } = await boot(page);
    const fileId = await upload(page, boardId, 'work.docx', wordDocument('Work'));
    await openStudio(page, studioPath(workspaceId, boardId, fileId));
    await fields(page).nth(1).fill('An hour of work');
    await expect.poll(() => studioKeys(page, 'localStorage')).toHaveLength(1);
    // The next upload is refused as a session that is over.
    await page.evaluate(async () => {
      const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
      const refusal = await backend.card('nowhere', 'nothing').catch((error: unknown) => error);
      const Refusal = (refusal as { constructor: new (status: number, body: object) => unknown })
        .constructor;
      backend.failNext('upload', new Refusal(401, { detail: 'no session' }));
    });
    await page.getByTestId('studio-save').click();
    await expect(studio(page)).toBeHidden();
    const kept = await studioKeys(page, 'localStorage');
    expect(kept, 'the draft outlives the session').toHaveLength(1);

    // Signed in (the page loaded), the reader's draft stays; another's goes.
    const theirs = `${DRAFTS}someone-else:${boardId}:${fileId}:1`;
    await page.evaluate((key) => {
      localStorage.setItem(
        key,
        JSON.stringify({ base: 1, savedAt: 1, body: { kind: 'text', text: 'x' } }),
      );
    }, theirs);
    await page.goto('/');
    await expect(page.getByTestId('board-page')).toBeVisible();
    await expect.poll(() => studioKeys(page, 'localStorage')).toEqual(kept);
  });

  test('a save over a newer version leaves no file behind, pressed again or not', async ({
    page,
  }) => {
    const { workspaceId, boardId } = await boot(page);
    const fileId = await upload(page, boardId, 'again.md', '# Again\n');
    await openStudio(page, studioPath(workspaceId, boardId, fileId));
    await page.getByTestId('studio-mode-edit').click();
    await page.getByTestId('studio-text-field').fill('# Again\n\nmine\n');
    await writeOver(page, boardId, fileId, 'again.md', '# Again\n\ntheirs\n');
    const named = () =>
      page.evaluate(async (boardId) => {
        const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
        const files = await backend.fileVersions.listFiles(boardId);
        return files.filter((file) => file.name === 'again.md').length;
      }, boardId);
    const before = await named();
    for (const _ of [1, 2, 3]) {
      await page.getByTestId('studio-save').click();
      await expect(page.getByTestId('studio-stale')).toBeVisible();
    }
    expect(await named()).toBe(before);
    await expect(page.getByTestId('studio-text-field')).toHaveValue('# Again\n\nmine\n');
    // Here a draft is kept: the newest opens at once, the changes kept as a draft in conflict.
    await page.getByTestId('studio-stale-reload').click();
    await expect(page.getByTestId('studio-version')).toHaveText('v2');
    await expect(page.getByTestId('studio-draft-conflict')).toBeVisible();
    await expect(page.getByTestId('studio-text-field')).toHaveValue('# Again\n\ntheirs\n');
  });

  test('a draft offered back is kept as it was until it is answered', async ({ page }) => {
    const { workspaceId, boardId } = await boot(page);
    const fileId = await upload(page, boardId, 'offer.md', '# Offer\n');
    const userId = await page.evaluate(
      () => (window as unknown as { fvociDev: Dev }).fvociDev.backend.userId,
    );
    const key = `${DRAFTS}${userId}:${boardId}:${fileId}:1`;
    const draft = JSON.stringify({
      base: 1,
      savedAt: Date.now() - 60_000,
      body: { kind: 'text', text: '# Offer\n\nyesterday\n' },
    });
    await page.evaluate(
      ({ key, draft }) => {
        localStorage.setItem(key, draft);
      },
      { key, draft },
    );
    await openStudio(page, studioPath(workspaceId, boardId, fileId));
    await expect(page.getByTestId('studio-draft-offer')).toBeVisible();
    await page.getByTestId('studio-mode-edit').click();
    await page.getByTestId('studio-text-field').fill('# Offer\n\nx\n');
    await page.waitForTimeout(800);
    expect(await page.evaluate((key) => localStorage.getItem(key), key)).toBe(draft);
    await page.getByTestId('studio-draft-restore').click();
    await expect(page.getByTestId('studio-text-field')).toHaveValue('# Offer\n\nyesterday\n');
  });

  test('a closed last tab is not kept for the browser tab', async ({ page }) => {
    const { workspaceId, boardId } = await boot(page);
    const fileId = await upload(page, boardId, 'one.md', '# One\n');
    await openStudio(page, studioPath(workspaceId, boardId, fileId));
    await expect.poll(() => studioKeys(page, 'sessionStorage')).toHaveLength(1);
    await page.getByTestId('studio-tab-close').click();
    await expect(studio(page)).toBeHidden();
    expect(await studioKeys(page, 'sessionStorage')).toEqual([]);
  });
});

test.describe('document studio: Back and the questions (a diary, no draft kept)', () => {
  test('Back takes away the question open, and asks again', async ({ page }) => {
    await changedInDiary(page);
    await page.goBack();
    await expect(asked(page)).toContainText('Leave without saving?');
    // Back on the question is "Cancel": the studio and the text stay.
    await page.goBack();
    await expect(asked(page)).toBeHidden();
    await expect(studio(page)).toBeVisible();
    await expect(page.getByTestId('studio-text-field')).toHaveValue(TYPED);
    // Asked again on the next.
    await page.goBack();
    await expect(asked(page)).toContainText('Leave without saving?');
    await page.keyboard.press('Escape');
    await expect(asked(page)).toBeHidden();

    // The tab's question, then Back: that one goes, and nothing opens over it.
    await page.getByTestId('studio-tab-close').click();
    await expect(asked(page)).toContainText('without saving?');
    await page.goBack();
    await expect(asked(page)).toBeHidden();
    await expect(studio(page)).toBeVisible();
    expect(await openDialogs(page)).toBe(0);

    // The picker, then Back: the same.
    await page.getByTestId('studio-open').click();
    await expect(page.getByTestId('studio-open-picker')).toBeVisible();
    await page.goBack();
    await expect(page.getByTestId('studio-open-picker')).toBeHidden();
    expect(await openDialogs(page)).toBe(0);
    await expect(page.getByTestId('studio-text-field')).toHaveValue(TYPED);

    // And Back still asks.
    await page.goBack();
    await expect(asked(page)).toContainText('Leave without saving?');
    await asked(page).getByRole('button', { name: 'Leave' }).click();
    await expect(studio(page)).toBeHidden();
  });

  test('"Open the newest version" asks before the changes are lost', async ({ page }) => {
    const { diaryId, fileId } = await changedInDiary(page);
    await writeOver(page, diaryId, fileId, 'journal.md', '# Journal\n\nfrom another device\n');
    await page.getByTestId('studio-save').click();
    await expect(page.getByTestId('studio-stale')).toBeVisible();
    await page.getByTestId('studio-stale-reload').click();
    await expect(asked(page)).toContainText('Open the newest version?');
    await asked(page).getByRole('button', { name: 'Cancel' }).click();
    await expect(page.getByTestId('studio-text-field')).toHaveValue(TYPED);
    await expect(page.getByTestId('studio-version')).toHaveText('v1');
    await page.getByTestId('studio-stale-reload').click();
    await asked(page).getByRole('button', { name: 'Open the newest' }).click();
    await expect(page.getByTestId('studio-version')).toHaveText('v2');
    await expect(page.getByTestId('studio-text-field')).toHaveValue(
      '# Journal\n\nfrom another device\n',
    );
  });

  test("the panel's link to the diary asks first", async ({ page }) => {
    await changedInDiary(page);
    const toggle = page.getByTestId('studio-inspector-toggle');
    if ((await toggle.getAttribute('aria-expanded')) !== 'true') await toggle.click();
    await page.getByTestId('studio-inspector-outline').click();
    await page.getByTestId('studio-container-link').click();
    await expect(asked(page)).toContainText('Leave without saving?');
    await asked(page).getByRole('button', { name: 'Cancel' }).click();
    await expect(studio(page)).toBeVisible();
    await expect(page.getByTestId('studio-text-field')).toHaveValue(TYPED);
  });
});

test.describe('document studio: on a phone, and long documents', () => {
  test('fields are 16px at least at any zoom, and a wide table scrolls in its box', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    const { workspaceId, boardId } = await boot(page);
    const cells = Array.from(
      { length: 14 },
      (_, index) => `<w:tc><w:p><w:r><w:t>column ${index}</w:t></w:r></w:p></w:tc>`,
    ).join('');
    const bytes = wordDocumentOf(
      `<w:p><w:r><w:t>A paragraph</w:t></w:r></w:p><w:tbl><w:tr>${cells}</w:tr></w:tbl>`,
    );
    const docx = await upload(page, boardId, 'wide.docx', bytes);
    const md = await upload(page, boardId, 'notes.md', '# Notes\n');
    const smallest = (selector: string): Promise<number> =>
      page.evaluate(
        (selector) =>
          Math.min(
            ...[...document.querySelectorAll(selector)].map((each) =>
              parseFloat(getComputedStyle(each).fontSize),
            ),
          ),
        selector,
      );
    await openStudio(page, studioPath(workspaceId, boardId, docx));
    for (const _ of [1, 2]) await page.getByTestId('studio-zoom-out').click();
    await expect(page.getByTestId('studio-zoom')).toHaveText('80%');
    expect(await smallest('textarea[data-studio-block]')).toBeGreaterThanOrEqual(16);
    // The table scrolls sideways in its own box, its cells a few words wide.
    const table = await page.getByTestId('studio-table').evaluate((one) => {
      const box = one.parentElement;
      const cell = one.querySelector('textarea');
      return { scrolls: !!box && box.scrollWidth > box.clientWidth, cell: cell?.clientWidth ?? 0 };
    });
    expect(table.scrolls).toBe(true);
    expect(table.cell).toBeGreaterThanOrEqual(80);
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    ).toBeLessThanOrEqual(0);

    await openStudio(page, studioPath(workspaceId, boardId, md));
    await page.getByTestId('studio-mode-edit').click();
    expect(await smallest('[data-testid="studio-text-field"]')).toBeGreaterThanOrEqual(16);
  });

  test('a long document opens at once, each field as tall as its text', async ({ page }) => {
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    const { workspaceId, boardId } = await boot(page);
    const long = 'A sentence of ordinary length in a long report. '.repeat(30);
    const paragraphs = Array.from(
      { length: 2000 },
      (_, index) => `<w:p><w:r><w:t>${index === 0 ? long : `Paragraph ${index}`}</w:t></w:r></w:p>`,
    ).join('');
    const fileId = await upload(page, boardId, 'long.docx', wordDocumentOf(paragraphs));
    const started = Date.now();
    await openStudio(page, studioPath(workspaceId, boardId, fileId));
    await expect(fields(page).first()).toBeVisible();
    // Generous for a slow runner: one forced layout a field took 30 s and more on WebKit.
    expect(Date.now() - started).toBeLessThan(15_000);
    await expect(fields(page)).toHaveCount(2000);
    const [first, second] = await fields(page).evaluateAll((all) =>
      all.slice(0, 2).map((one) => one.getBoundingClientRect().height),
    );
    expect(first).toBeGreaterThan((second ?? 0) * 2);
    await fields(page).nth(1).fill('Paragraph one, changed');
    expect(errors).toEqual([]);
  });
});

test.describe('document studio: where Hangul documents are switched off', () => {
  test('neither offers nor opens one, and offers it as a download', async ({ page }) => {
    await openCard(page, '?hwp=0');
    const row = await attach(
      page,
      'off.hwpx',
      Buffer.from(hangulDocument('꺼짐')),
      'application/hwp+zip',
    );
    await row.getByRole('link', { name: 'off.hwpx' }).click();
    await expect(viewer(page)).toBeVisible();
    await expect(page.getByTestId('file-viewer-notice')).toContainText("can't be previewed");
    await expect(page.getByTestId('file-viewer-studio')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(viewer(page)).toBeHidden();

    const { workspaceId, boardId } = await page.evaluate(async () => {
      const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
      const [workspace] = await backend.workspaces();
      const boards = await backend.boards(workspace?.id ?? '');
      const board = boards.find((each) => each.title.startsWith('Project schedule'));
      return { workspaceId: workspace?.id ?? '', boardId: board?.id ?? '' };
    });
    const hwpx = await upload(page, boardId, 'switched-off.hwpx', hangulDocument('꺼짐'));
    const docx = await upload(page, boardId, 'beside.docx', wordDocument('Beside'));
    await openStudio(page, studioPath(workspaceId, boardId, docx));
    await page.getByTestId('studio-open').click();
    await expect(page.getByTestId('studio-open-file').first()).toBeVisible();
    const listed = await page.getByTestId('studio-open-file').allTextContents();
    expect(listed.some((name) => name.includes('.hwpx'))).toBe(false);
    expect(listed.some((name) => name.includes('beside.docx'))).toBe(true);
    await page.keyboard.press('Escape');

    await goInside(page, studioPath(workspaceId, boardId, hwpx));
    await expect(studio(page)).toHaveAttribute('data-status', 'failed');
    await expect(page.getByTestId('studio-failed')).toContainText("can't be previewed or edited");
    const download = page.waitForEvent('download');
    await page.getByTestId('studio-download').click();
    expect((await download).suggestedFilename()).toBe('switched-off.hwpx');
    await expect(fields(page)).toHaveCount(0);
  });
});
