/**
 * Live end-to-end flows against a real `fvoci-server`, PostgreSQL and the built SPA:
 *   1. 1-click EDU / IRB / TEAM starter templates from lazy `TemplatePicker`
 *      (including IRB non-PII recruitment consent form via `board_forms`).
 *   2. Wiki revision unified line diff, 1-click non-destructive restore,
 *      immutable SHA-256 ELN sealing, receipt download, and distinct PI
 *      counter-sign (`점검자 확인`).
 */
import { expect, test, type APIRequestContext } from '@playwright/test';

import { sidebar } from '../e2e/shell.support.ts';

import {
  boardPath,
  makeBoard,
  person,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';
import { paragraph, rows, versions } from './versions.support.ts';

test.use({ locale: 'en-US' });

async function patchPageBody(api: APIRequestContext, pageUrl: string, text: string): Promise<void> {
  const current = (await (await api.get(pageUrl)).json()) as Schemas['Page'];
  const res = await api.patch(pageUrl, {
    data: { body: paragraph(text), readAt: current.updatedAt },
  });
  expect(res.ok()).toBe(true);
}

test('creates EDU and IRB starter template kits atomically from TemplatePicker', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('starter-owner');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const seed = await makeBoard(api, { title: 'Seed board' });
  const errors = watchErrors(page);

  await page.goto(boardPath(seed, seed.viewId));
  await signInOnPage(page, owner);

  // Open lazy TemplatePicker and trigger 1-click IRB recruitment kit.
  await sidebar(page).getByTestId('add-board').click();
  const picker = page.getByTestId('template-picker');
  await picker.getByTestId('new-tab-kits').click();
  await expect(picker.getByTestId('starter-templates')).toBeVisible();
  await expect(picker.getByTestId('create-starter-edu_lab_seminar')).toBeEnabled();
  await expect(picker.getByTestId('create-starter-irb_recruitment')).toBeEnabled();
  await expect(picker.getByTestId('create-starter-team_project')).toBeEnabled();

  const irbResponse = page.waitForResponse(
    (res) =>
      res.request().method() === 'POST' &&
      res.url().endsWith(`/api/v1/w/${seed.workspaceId}/starter-templates`) &&
      res.status() === 201,
  );
  await picker.getByTestId('create-starter-irb_recruitment').click();
  const irbCreated = (await (await irbResponse).json()) as Schemas['StarterTemplateCreated'];
  expect(irbCreated.preset).toBe('irb_recruitment');
  expect(irbCreated.containers).toHaveLength(2);
  expect(irbCreated.form?.consentText.length ?? 0).toBeGreaterThan(20);
  const irbBoard = irbCreated.containers[0];
  expect(irbBoard?.kind).toBe('board');

  // Verify the server persisted the immutable IRB consent form on the screening board.
  const formsRes = await api.get(
    `/api/v1/w/${seed.workspaceId}/boards/${irbBoard?.id ?? ''}/forms`,
  );
  expect(formsRes.ok()).toBe(true);
  const forms = (await formsRes.json()) as Schemas['BoardForm'][];
  expect(forms).toHaveLength(1);
  expect(forms[0]?.consentText.length ?? 0).toBeGreaterThan(20);
  // Made off: it takes no answer until the researcher approves its consent wording.
  expect(forms[0]?.enabled).toBe(false);

  // Also create the EDU Lab Seminar kit in 1 click.
  await sidebar(page).getByTestId('add-board').click();
  await picker.getByTestId('new-tab-kits').click();
  const eduResponse = page.waitForResponse(
    (res) =>
      res.request().method() === 'POST' &&
      res.url().endsWith(`/api/v1/w/${seed.workspaceId}/starter-templates`) &&
      res.status() === 201,
  );
  await picker.getByTestId('create-starter-edu_lab_seminar').click();
  const eduCreated = (await (await eduResponse).json()) as Schemas['StarterTemplateCreated'];
  expect(eduCreated.preset).toBe('edu_lab_seminar');
  expect(eduCreated.containers.map((c) => c.kind)).toEqual(['board', 'wiki']);

  await expect(page.locator('[data-problem]')).toHaveCount(0);
  await api.dispose();
  expect(errors).toEqual([]);
});

test('diffs and restores wiki revisions, seals with SHA-256, downloads receipt, and PI counter-signs', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const author = person('eln-author');
  const pi = person('eln-pi');
  await register(base, author);
  await register(base, pi);
  const api = await signedIn(base, author);
  const seed = await makeBoard(api, { title: 'Lab Hub', members: [{ who: pi, role: 'editor' }] });
  const ws = `/api/v1/w/${seed.workspaceId}`;

  const wiki = (await (
    await api.post(`${ws}/wikis`, { data: { title: 'ELN Lab Notebook', visibility: 'open' } })
  ).json()) as Schemas['Container'];
  const piUsers = (await (
    await api.get(`${ws}/users`, { params: { search: pi.username } })
  ).json()) as Schemas['User'][];
  const piUser = piUsers.find((u) => u.username === pi.username);
  expect(piUser).toBeTruthy();
  const addedPi = await api.post(`${ws}/containers/${wiki.id}/members`, {
    data: { userId: piUser?.id ?? '', role: 'editor' },
  });
  expect(addedPi.ok()).toBe(true);
  const pageMade = (await (
    await api.post(`${ws}/wikis/${wiki.id}/pages`, { data: { title: 'HPLC Assay Log' } })
  ).json()) as Schemas['Page'];
  const pageApi = `${ws}/wikis/${wiki.id}/pages/${pageMade.id}`;

  await patchPageBody(api, pageApi, 'Initial buffer pH 7.0');
  await patchPageBody(api, pageApi, 'Updated buffer pH 7.4 with internal standard');

  const pagePath = `/w/${seed.workspaceId}/wikis/${wiki.id}/${pageMade.id}`;
  const authorCtx = await browser.newContext({ locale: 'en-US', baseURL: base });
  const authorPage = await authorCtx.newPage();
  const authorErrors = watchErrors(authorPage);
  await authorPage.goto(pagePath);
  await signInOnPage(authorPage, author);
  await expect(authorPage.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');

  // Open lazy WikiRevisionsDialog and verify unified line diff between v1 and v2.
  await authorPage.getByTestId('page-menu').click();
  await authorPage.locator('[data-action="versions"]').click();
  await expect(versions(authorPage)).toBeVisible();
  await expect(rows(authorPage)).toHaveCount(2);

  await rows(authorPage).first().click();
  await authorPage.getByTestId('wiki-rev-tab-diff').click();
  await expect(authorPage.getByTestId('wiki-diff-hunks')).toBeVisible();
  await expect(authorPage.getByTestId('wiki-diff-stats')).toContainText('+1 / -1');
  await expect(authorPage.getByTestId('wiki-line-diff')).toContainText('Initial buffer pH 7.0');
  await expect(authorPage.getByTestId('wiki-line-diff')).toContainText(
    'Updated buffer pH 7.4 with internal standard',
  );

  // Seal v2 with canonical SHA-256 digest and verify self-sign-off separation + receipt download.
  await authorPage.getByTestId('wiki-rev-tab-seal').click();
  await authorPage.getByTestId('wiki-seal-note-input').fill('Run #108 validated');
  await authorPage.getByTestId('wiki-seal-submit').click();
  await expect(authorPage.getByTestId('wiki-seal-digest')).toHaveText(/^[0-9a-f]{64}$/);
  await expect(authorPage.getByTestId('wiki-seal-verified-badge')).toHaveAttribute(
    'data-verified',
    'true',
  );
  await expect(authorPage.getByTestId('wiki-seal-self-hint')).toBeVisible();
  await expect(authorPage.getByTestId('wiki-signoff-submit')).toHaveCount(0);

  const [download] = await Promise.all([
    authorPage.waitForEvent('download'),
    authorPage.getByTestId('wiki-seal-receipt').click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/\.html$/);

  // Restore v1 non-destructively (creates v3 with cause=restored, preserves v2 seal).
  await rows(authorPage).nth(1).click();
  await expect(authorPage.getByTestId('body-version-restore')).toBeVisible();
  await authorPage.getByTestId('body-version-restore').click();
  await authorPage.getByTestId('confirm-dialog').getByRole('button', { name: 'Restore' }).click();
  await expect(versions(authorPage)).toHaveCount(0);
  await expect(authorPage.getByTestId('page-body')).toContainText('Initial buffer pH 7.0');

  // Verify v2 seal remains cryptographically valid after v3 restore.
  const verifyRes = await api.get(`${pageApi}/body-versions/2/seal/verify`);
  expect(verifyRes.ok()).toBe(true);
  const verified = (await verifyRes.json()) as Schemas['SealVerification'];
  expect(verified.verified).toBe(true);

  // Distinct PI user signs in, opens sealed v2, and counter-signs (`점검자 확인`).
  const piCtx = await browser.newContext({ locale: 'en-US', baseURL: base });
  const piPage = await piCtx.newPage();
  const piErrors = watchErrors(piPage);
  await piPage.goto(pagePath);
  await signInOnPage(piPage, pi);
  await expect(piPage.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');

  await piPage.getByTestId('page-menu').click();
  await piPage.locator('[data-action="versions"]').click();
  await expect(rows(piPage)).toHaveCount(3);
  await versions(piPage).locator('[data-version="2"]').click();
  await piPage.getByTestId('wiki-rev-tab-seal').click();
  await expect(piPage.getByTestId('wiki-seal-verified-badge')).toHaveAttribute(
    'data-verified',
    'true',
  );
  await piPage.getByTestId('wiki-signoff-note-input').fill('PI review approved');
  await piPage.getByTestId('wiki-signoff-submit').click();
  await expect(piPage.getByTestId('wiki-seal-signoff-row')).toContainText(pi.username);
  await expect(piPage.getByTestId('wiki-seal-signoff-row')).toContainText('PI review approved');
  await expect(
    versions(piPage).locator('[data-version="2"]').getByTestId('wiki-version-signed-badge'),
  ).toBeVisible();

  await authorCtx.close();
  await piCtx.close();
  await api.dispose();
  expect([...authorErrors, ...piErrors]).toEqual([]);
});
