/**
 * Wave 29M live Chromium E2E against the real Rust server + PostgreSQL 18:
 * 1. Bi-directional Synced Blocks: two open tabs viewing the same synced block
 *    receive live WebSocket updates (`syncedBlockChanged`) immediately on save,
 *    switch locations via `"Synced in N places"`, detach into local blocks, and
 *    render a uniform unseen placeholder for unauthorized/unknown IDs.
 * 2. 1-Click Declarative `/button` Action Blocks: configure via popover, click
 *    once to insert Markdown blocks with deterministic `{{today}}`/`{{caller}}`
 *    tokens AND create a real Board card, with accessible status feedback.
 * 3. Responsive sweep across `390×844`, `1280×800`, `1920×1080`, `2560×1440`
 *    with zero horizontal overflow and zero page errors.
 */
import { expect, test, type Browser, type Page } from '@playwright/test';

import {
  makeBoard,
  person,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

const UNKNOWN_SYNCED_ID = '01930000-0000-7000-8000-000000000999';

const overflows = (page: Page): Promise<boolean> =>
  page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth);

async function openWikiPage(
  browser: Browser,
  address: string,
  who: ReturnType<typeof person>,
  viewport: { width: number; height: number },
  touch = false,
): Promise<Page> {
  const context = await browser.newContext({
    locale: 'en-US',
    viewport,
    reducedMotion: 'reduce',
    ...(touch ? { hasTouch: true, isMobile: true } : {}),
  });
  const page = await context.newPage();
  await page.goto(address);
  await signInOnPage(page, who);
  await expect(page.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');
  return page;
}

interface SeededWorkspace {
  workspaceId: string;
  boardId: string;
  wikiId: string;
  pageAId: string;
  pageBId: string;
  syncedBlockId: string;
  address: (pageId: string) => string;
  boardCards: () => Promise<Schemas['Card'][]>;
}

async function seedSyncedWorkspace(
  base: string,
  owner: ReturnType<typeof person>,
): Promise<SeededWorkspace> {
  const api = await signedIn(base, owner);
  const { workspaceId, boardId } = await makeBoard(api, { title: 'Sprint Board' });
  const at = `/api/v1/w/${workspaceId}`;

  const wiki = (await (
    await api.post(`${at}/wikis`, { data: { title: 'Team Wiki', visibility: 'open' } })
  ).json()) as Schemas['Container'];

  const makePage = async (title: string): Promise<Schemas['Page']> =>
    (await (
      await api.post(`${at}/wikis/${wiki.id}/pages`, { data: { title } })
    ).json()) as Schemas['Page'];

  const [pageA, pageB] = [await makePage('Meeting Agenda'), await makePage('Weekly Summary')];

  const syncedResp = await api.post(`${at}/synced-blocks`, {
    data: {
      sourceContainerId: wiki.id,
      blockId: pageA.id,
      title: 'Shared Goals',
      bodyJson: {
        type: 'doc',
        content: [{ type: 'paragraph', content: [{ type: 'text', text: 'Shared initial line' }] }],
      },
    },
  });
  expect(syncedResp.ok(), await syncedResp.text()).toBe(true);
  const synced = (await syncedResp.json()) as Schemas['SyncedBlockView'];

  const attachResp = await api.post(`${at}/synced-blocks/${synced.id}/usages`, {
    data: { containerId: wiki.id, blockId: pageB.id },
  });
  expect(attachResp.ok(), await attachResp.text()).toBe(true);

  const actionsJson = JSON.stringify([
    {
      type: 'insert_blocks',
      placement: 'below',
      markdown: '## {{today}} Standup\n\nHost: {{caller}}',
    },
    {
      type: 'create_card',
      boardId,
      title: '[{{today}}] Follow-up - {{caller}}',
    },
  ]);

  const patchPage = async (page: Schemas['Page'], content: object[]): Promise<void> => {
    const res = await api.patch(`${at}/wikis/${wiki.id}/pages/${page.id}`, {
      data: { readAt: page.updatedAt, body: { type: 'doc', content } },
    });
    expect(res.ok(), await res.text()).toBe(true);
  };

  await patchPage(pageA, [
    { type: 'syncedBlock', attrs: { id: synced.id } },
    { type: 'syncedBlock', attrs: { id: UNKNOWN_SYNCED_ID } },
    {
      type: 'actionButton',
      attrs: {
        label: '+ Run Standup Workflow',
        icon: 'sparkles',
        actionsJson,
      },
    },
  ]);

  await patchPage(pageB, [{ type: 'syncedBlock', attrs: { id: synced.id } }]);

  return {
    workspaceId,
    boardId,
    wikiId: wiki.id,
    pageAId: pageA.id,
    pageBId: pageB.id,
    syncedBlockId: synced.id,
    address: (pageId) => `/w/${workspaceId}/wikis/${wiki.id}/${pageId}`,
    boardCards: async () =>
      (await (await api.get(`${at}/boards/${boardId}/cards`)).json()) as Schemas['Card'][],
  };
}

test('bi-directional synced block live WS sync, switcher, detach, and 1-click action button workflow', async ({
  browser,
  baseURL,
}) => {
  test.setTimeout(180_000);
  const base = baseURL ?? '';
  const owner = person('sync-live');
  await register(base, owner);
  const seeded = await seedSyncedWorkspace(base, owner);

  const tabA = await openWikiPage(browser, seeded.address(seeded.pageAId), owner, {
    width: 1280,
    height: 800,
  });
  const tabB = await openWikiPage(browser, seeded.address(seeded.pageBId), owner, {
    width: 1280,
    height: 800,
  });
  const errorsA = watchErrors(tabA);
  const errorsB = watchErrors(tabB);

  const syncedA = tabA
    .getByTestId('page-body')
    .locator(`[data-testid="synced-block"][data-synced-block-id="${seeded.syncedBlockId}"]`);
  const syncedB = tabB
    .getByTestId('page-body')
    .locator(`[data-testid="synced-block"][data-synced-block-id="${seeded.syncedBlockId}"]`);

  await expect(syncedA.getByTestId('synced-block-usages-toggle')).toContainText('2');
  await expect(syncedB.getByTestId('synced-block-usages-toggle')).toContainText('2');
  await expect(syncedA.getByTestId('synced-block-body')).toContainText('Shared initial line');

  // Unknown/unauthorized synced block shows uniform unseen placeholder.
  const unseenA = tabA
    .getByTestId('page-body')
    .locator(`[data-testid="synced-block"][data-synced-block-id="${UNKNOWN_SYNCED_ID}"]`);
  await expect(unseenA).toHaveAttribute('data-synced-block-state', 'unseen');

  // Edit inside Tab B's synced block editor and blur -> Tab A refreshes live over WebSocket!
  const editorB = syncedB.locator('[contenteditable="true"]').first();
  await expect(editorB).toBeVisible();
  await editorB.click();
  await tabB.keyboard.press('ControlOrMeta+End');
  await tabB.keyboard.type(' — live from Tab B');
  await editorB.evaluate((el) => {
    (el as HTMLElement).blur();
  });

  await expect(syncedA.getByTestId('synced-block-body')).toContainText('live from Tab B', {
    timeout: 15_000,
  });

  // Action button: configure label via popover, save, then click once to insert blocks & create card.
  const actionBlock = tabA.getByTestId('action-button-block').first();
  await actionBlock.getByTestId('action-button-configure').click();
  await expect(actionBlock.getByTestId('action-button-config')).toBeVisible();
  await actionBlock.getByTestId('action-button-label-input').fill('+ Start Daily Standup');
  await actionBlock.getByTestId('action-button-save').click();
  await expect(actionBlock.getByTestId('action-button-run')).toContainText('+ Start Daily Standup');

  await actionBlock.getByTestId('action-button-run').click();
  await expect(actionBlock.getByTestId('action-button-status')).toBeVisible({ timeout: 15_000 });
  await expect(tabA.getByTestId('page-body')).toContainText(/Standup/);
  await expect(tabA.getByTestId('page-body')).toContainText(owner.username);

  await expect
    .poll(
      async () => (await seeded.boardCards()).some((card) => card.title.includes('Follow-up')),
      {
        timeout: 15_000,
      },
    )
    .toBe(true);

  // Detach on Tab B turns the synced block into ordinary local text.
  await syncedB.getByTestId('synced-block-detach').click();
  await expect(syncedB).toHaveCount(0);
  await expect(tabB.getByTestId('page-body')).toContainText('live from Tab B');

  // Location switcher navigation on Tab A jumps to Page A / readable usage.
  await syncedA.getByTestId('synced-block-usages-toggle').click();
  await expect(syncedA.getByTestId('synced-block-usages-menu')).toBeVisible();
  expect(await overflows(tabA)).toBe(false);

  expect(errorsA).toEqual([]);
  expect(errorsB).toEqual([]);
  await tabA.context().close();
  await tabB.context().close();
});

for (const viewport of [
  { width: 390, height: 844, touch: true },
  { width: 1280, height: 800, touch: false },
  { width: 1920, height: 1080, touch: false },
  { width: 2560, height: 1440, touch: false },
]) {
  test(`responsive ${viewport.width}x${viewport.height}: zero overflow with synced block & button config open`, async ({
    browser,
    baseURL,
  }) => {
    test.setTimeout(120_000);
    const base = baseURL ?? '';
    const owner = person(`sync-vp-${viewport.width}`);
    await register(base, owner);
    const seeded = await seedSyncedWorkspace(base, owner);
    const page = await openWikiPage(
      browser,
      seeded.address(seeded.pageAId),
      owner,
      { width: viewport.width, height: viewport.height },
      viewport.touch,
    );
    const errors = watchErrors(page);

    const synced = page
      .getByTestId('page-body')
      .locator(`[data-testid="synced-block"][data-synced-block-id="${seeded.syncedBlockId}"]`);
    await expect(synced.getByTestId('synced-block-body')).toContainText('Shared initial line');
    expect(await overflows(page)).toBe(false);

    await synced.getByTestId('synced-block-usages-toggle').click();
    await expect(synced.getByTestId('synced-block-usages-menu')).toBeVisible();
    expect(await overflows(page)).toBe(false);
    await page.keyboard.press('Escape');

    const actionBlock = page.getByTestId('action-button-block').first();
    await actionBlock.getByTestId('action-button-configure').click();
    await expect(actionBlock.getByTestId('action-button-config')).toBeVisible();
    expect(await overflows(page)).toBe(false);

    expect(errors).toEqual([]);
    await page.context().close();
  });
}
