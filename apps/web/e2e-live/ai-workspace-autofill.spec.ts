/**
 * Live end-to-end verification for Wave 29P against the real Rust + PG18 server
 * and fake Anthropic loopback (`tools/fake-anthropic.ts`):
 * - Calm unconfigured state when org AI is off (`Mod+J`).
 * - Workspace-wide cited AI Q&A (`Mod+J`), clickable `[1]` citation chip expanding
 *   its source card, 1-click jump to the cited card/page, and zero Diary / private leak.
 * - Board DB AI property autofill from both Card Dialog inline trigger (`text`)
 *   and `BulkBar` multi-card batch (`multiSelect`) persisted across reload.
 * - Responsive sweep across `390x844`, `1280x800`, `1920x1080`, and `2560x1440`.
 */
import { expect, test, type APIRequestContext } from '@playwright/test';

import { primaryKey } from '../e2e/keyboard.support.ts';

import {
  ADMIN,
  boardPath,
  invitation,
  makeBoard,
  person,
  register,
  type Schemas,
  serverPlaces,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'ko-KR' });

interface ProviderRequest {
  method: string;
  path: string;
  body: unknown;
}

function anthropicUrl(base: string): string {
  const { anthropic } = serverPlaces(base);
  if (!anthropic) throw new Error('the live server has no fake Anthropic API');
  return anthropic;
}

async function providerRequests(base: string): Promise<ProviderRequest[]> {
  return (await (await fetch(`${anthropicUrl(base)}/_fake/requests`)).json()) as ProviderRequest[];
}

async function administered(api: APIRequestContext): Promise<string> {
  const organizations = (await (
    await api.get('/api/v1/users/me/organizations')
  ).json()) as Schemas['UserOrganization'][];
  const orgId = organizations.find((one) => one.role === 'admin')?.id;
  if (!orgId) throw new Error('the administrator administers no organization');
  return orgId;
}

test('Wave 29P: workspace cited AI Q&A (Mod+J), zero Diary/private leak, board AI autofill, and responsive sweep', async ({
  browser,
  baseURL,
}) => {
  test.setTimeout(150_000);
  const base = baseURL ?? '';
  await invitation(base);
  const admin = await signedIn(base, ADMIN);
  const orgId = await administered(admin);
  // What this test made in the shared workspace, removed at its end: an open board's
  // numbered cards would otherwise be found by the `#N` searches of the tests after it.
  const made: { api: APIRequestContext; path: string }[] = [];

  try {
    // Ensure AI starts disabled so we verify the calm unconfigured state first.
    await admin.put(`/api/v1/org/${orgId}/ai`, { data: { enabled: false, model: '' } });

    const owner = person('qa-owner');
    const member = person('qa-member');
    await register(base, owner);
    await register(base, member);
    const ownerApi = await signedIn(base, owner);
    const memberApi = await signedIn(base, member);

    // Member creates an open board (which includes `note` text property) and adds a `multiSelect` property.
    const openBoard = await makeBoard(memberApi, {
      title: '릴리스 보드',
      visibility: 'open',
      cards: [
        { title: '스테이징 배포 일정', status: 'To do' },
        { title: '마이그레이션 점검', status: 'To do' },
      ],
    });
    const patchBoard = await memberApi.patch(
      `/api/v1/w/${openBoard.workspaceId}/containers/${openBoard.boardId}`,
      {
        data: {
          updatedCardProperties: [
            {
              id: 'prop-tags',
              name: '태그',
              type: 'multiSelect',
              options: [
                { id: 'opt-backend', label: '백엔드', color: 'blue' },
                { id: 'opt-release', label: '배포', color: 'green' },
              ],
            },
          ],
        },
      },
    );
    expect(patchBoard.ok(), await patchBoard.text()).toBe(true);
    made.push({
      api: memberApi,
      path: `/api/v1/w/${openBoard.workspaceId}/containers/${openBoard.boardId}`,
    });

    // Owner creates a private board with a secret canary that `member` is NOT a member of.
    const privateBoard = await makeBoard(ownerApi, {
      title: '임원 비공개 보드',
      visibility: 'private',
      cards: [{ title: 'LIVE_PRIVATE_CANARY_88421', status: 'To do' }],
    });
    expect(privateBoard.boardId).toBeTruthy();
    made.push({
      api: ownerApi,
      path: `/api/v1/w/${privateBoard.workspaceId}/containers/${privateBoard.boardId}`,
    });

    // Member creates a personal Diary entry containing a unique canary token.
    const memberWorkspaces = (await (
      await memberApi.get('/api/v1/users/me/workspaces')
    ).json()) as Schemas['UserWorkspace'][];
    const own = memberWorkspaces.find((ws) => ws.kind === 'personal');
    if (!own) throw new Error('missing personal workspace');
    const diary = (await (
      await memberApi.post(`/api/v1/w/${own.id}/diaries`, { data: { ifNone: true } })
    ).json()) as Schemas['Container'];
    const entry = (await (
      await memberApi.post(`/api/v1/w/${own.id}/diaries/${diary.id}/entries`, {
        data: { date: '2025-05-14' },
      })
    ).json()) as { id: string; updatedAt: number };
    await memberApi.patch(`/api/v1/w/${own.id}/diaries/${diary.id}/entries/${entry.id}`, {
      data: {
        readAt: entry.updatedAt,
        body: {
          type: 'doc',
          content: [
            { type: 'paragraph', content: [{ type: 'text', text: 'LIVE_DIARY_CANARY_99312' }] },
          ],
        },
      },
    });

    const context = await browser.newContext({
      locale: 'en-US',
      viewport: { width: 1280, height: 800 },
    });
    const page = await context.newPage();
    const errors = watchErrors(page);

    await page.goto(boardPath(openBoard, openBoard.viewId));
    await signInOnPage(page, member);
    await expect(page.getByTestId('open-workspace-ai')).toBeVisible();

    // 1. Calm unconfigured state when org AI is off (`Mod+J`).
    const modJ = await primaryKey(page, 'j');
    await page.keyboard.press(modJ);
    const qaDialog = page.getByTestId('workspace-ai-dialog');
    await expect(qaDialog).toBeVisible();
    await expect(qaDialog.getByTestId('workspace-ai-unconfigured')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(qaDialog).toHaveCount(0);

    // 2. Enable org AI and reload so client availability cache refreshes cleanly.
    await admin.put(`/api/v1/org/${orgId}/ai`, { data: { enabled: true, model: '' } });
    await page.reload();
    await expect(page.getByTestId('open-workspace-ai')).toBeVisible();

    // 3. Workspace-wide cited Q&A via Mod+J -> clickable [1] citation -> expand -> 1-click jump.
    await page.keyboard.press(modJ);
    await expect(qaDialog).toBeVisible();
    await qaDialog.getByTestId('workspace-ai-input').fill('스테이징 배포 일정 알려줘');
    await qaDialog.getByTestId('workspace-ai-submit').click();
    await expect(qaDialog.getByTestId('ai-qa-cite-1').first()).toBeVisible();
    await qaDialog.getByTestId('ai-qa-cite-1').first().click();
    await expect(qaDialog.getByTestId('ai-qa-excerpt-1')).toBeVisible();

    // Responsive sweep across all 4 required viewports with zero horizontal overflow.
    for (const vp of [
      { width: 390, height: 844 },
      { width: 1280, height: 800 },
      { width: 1920, height: 1080 },
      { width: 2560, height: 1440 },
    ]) {
      await page.setViewportSize(vp);
      await expect(qaDialog).toBeVisible();
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      expect(overflow, `no horizontal overflow at ${vp.width}x${vp.height}`).toBeLessThanOrEqual(1);
    }
    await page.setViewportSize({ width: 1280, height: 800 });

    // 1-click citation jump opens the cited card dialog cleanly.
    await qaDialog.getByTestId('ai-qa-jump-1').click();
    await expect(qaDialog).toHaveCount(0);
    await expect(page.getByTestId('card-dialog')).toBeVisible();

    // 4. Zero Diary & Private leak check against real PG18 + fake Anthropic logs.
    const beforeCanary = (await providerRequests(base)).length;
    for (const canary of ['LIVE_DIARY_CANARY_99312', 'LIVE_PRIVATE_CANARY_88421']) {
      const resp = await memberApi.post(`/api/v1/w/${openBoard.workspaceId}/ai/ask`, {
        data: { question: canary },
      });
      expect(resp.status()).toBe(200);
      const body = (await resp.json()) as { answerMarkdown: string; citations: unknown[] };
      expect(body.citations).toEqual([]);
      expect(body.answerMarkdown).toBe('');
    }
    expect((await providerRequests(base)).length).toBe(beforeCanary);

    // 5. Card Dialog inline AI property autofill (`note` text property) + persistence across reload.
    await page.getByTestId('card-ai-autofill-note').click();
    const autofillDialog = page.getByTestId('board-ai-autofill-dialog');
    await expect(autofillDialog).toBeVisible();
    await autofillDialog.getByTestId('ai-autofill-submit').click();
    await expect(autofillDialog.getByTestId('ai-autofill-result')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(
      page.getByTestId('card-properties').getByRole('textbox', { name: 'Note' }),
    ).toHaveValue('AI 요약: 배포 준비 완료');

    // Verify persistence on reload.
    await page.reload();
    await expect(
      page.getByTestId('card-properties').getByRole('textbox', { name: 'Note' }),
    ).toHaveValue('AI 요약: 배포 준비 완료');
    await page.keyboard.press('Escape');

    // 6. BulkBar multi-card selection + batch autofill (`prop-tags` multiSelect).
    const cardLocator = page.locator('[data-card]');
    await cardLocator.nth(0).click({ modifiers: ['ControlOrMeta'] });
    await cardLocator.nth(1).click({ modifiers: ['ControlOrMeta'] });
    await expect(page.getByTestId('selection-bar')).toBeVisible();
    await page.getByTestId('bulk-ai-autofill').click();
    await expect(autofillDialog).toBeVisible();
    await autofillDialog.locator('[data-property-id="prop-tags"]').click();
    await autofillDialog.locator('[data-preset="keywords"]').click();
    await autofillDialog.getByTestId('ai-autofill-submit').click();
    await expect(autofillDialog.getByTestId('ai-autofill-result')).toBeVisible();
    await page.keyboard.press('Escape');

    // Verify `multiSelect` option ID persisted atomically in PostgreSQL on both cards.
    for (const cardId of Object.values(openBoard.cards)) {
      const saved = (await (
        await memberApi.get(`/api/v1/w/${openBoard.workspaceId}/cards/${cardId}`)
      ).json()) as Schemas['Card'];
      expect(saved.properties['prop-tags']).toEqual(['opt-backend']);
    }

    expect(errors).toEqual([]);
    await context.close();
  } finally {
    for (const { api, path } of made) {
      const removed = await api.delete(path);
      expect(removed.ok(), await removed.text()).toBe(true);
      await api.dispose();
    }
    await admin.put(`/api/v1/org/${orgId}/ai`, { data: { enabled: false, model: '' } });
    await admin.dispose();
  }
});
