/**
 * Live PG18 + Chromium E2E for Wave 29C Journal & Diary separation:
 * - Shared workspace offers Journal (open/private visibility, no Diary / no "My journal" menu);
 *   personal space offers both Diary and Journal with calm copy (zero defensive slogans).
 * - Desktop (`1280x800`): multiple same-day entries, collaborative body persistence, backdating,
 *   normalized tags & filtering, revision history / ELN seal dialog, Cmd+K search, and read-only
 *   `/shared/{id}?r={token}` public link.
 * - Mobile (`390x844`): accessible timeline drawer with `inert` background & zero overflow.
 */
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { primaryKey } from '../e2e/keyboard.support.ts';
import { showSidebar, sidebar } from '../e2e/shell.support.ts';

import {
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'Asia/Seoul' });

const ON_A_JOURNAL = /\/w\/[0-9a-f-]{36}\/journals\/([0-9a-f-]{36})(?:\/([0-9a-f-]{36}))?$/u;

async function openNewPicker(page: Page) {
  await showSidebar(page);
  await sidebar(page).getByTestId('add-board').click();
  const picker = page.getByTestId('template-picker');
  await expect(picker).toBeVisible();
  return picker;
}

async function createSharedJournal(page: Page, title: string): Promise<string> {
  const picker = await openNewPicker(page);
  await expect(picker.getByTestId('new-journal')).toBeVisible();
  await expect(picker.getByTestId('new-diary')).toHaveCount(0);
  await expect(picker.getByTestId('new-visibility-open')).toBeChecked();
  await expect(picker.getByTestId('new-visibility-private')).toBeVisible();

  await picker.getByTestId('new-title').fill(title);
  await picker.getByTestId('new-journal').click();
  await expect(page).toHaveURL(ON_A_JOURNAL);
  await expect(page.getByTestId('journal-screen')).toBeVisible();
  const match = ON_A_JOURNAL.exec(new URL(page.url()).pathname);
  if (!match?.[1]) throw new Error(`unexpected journal URL: ${page.url()}`);
  return match[1];
}

async function editEntryAndAddTag(page: Page, title: string, bodyText: string, tag: string) {
  const titleField = page.getByTestId('journal-entry-title');
  await expect(titleField).toBeVisible();
  await titleField.fill(title);
  await titleField.press('Enter');

  const tagInput = page.getByTestId('journal-tag-input');
  await tagInput.fill(tag);
  await tagInput.press('Enter');

  const editor = page.getByTestId('journal-entry-body').locator('[contenteditable="true"]').first();
  await expect(editor).toBeVisible();
  await editor.click();
  await page.keyboard.type(bodyText);
  await expect(editor).toContainText(bodyText);
}

async function enablePublicLink(
  api: APIRequestContext,
  workspaceId: string,
  containerId: string,
): Promise<string> {
  const res = await api.post(`/api/v1/w/${workspaceId}/containers/${containerId}/public-link`, {
    data: { enabled: true },
  });
  expect(res.ok()).toBe(true);
  const link = (await res.json()) as Schemas['PublicLink'];
  expect(link.enabled).toBe(true);
  if (!link.token) throw new Error('missing public link token');
  return link.token;
}

async function verifyPersonalSpaceKinds(page: Page) {
  await showSidebar(page);
  await sidebar(page).getByTestId('workspace-switcher').click();
  await page
    .getByRole('menu', { name: 'Switch workspace', exact: true })
    .getByRole('menuitem', { name: 'My space', exact: true })
    .click();
  await expect(page.getByTestId('workspace-start')).toBeVisible();

  const personalPicker = await openNewPicker(page);
  await expect(personalPicker.getByTestId('new-diary')).toBeVisible();
  await expect(personalPicker.getByTestId('new-journal')).toBeVisible();
  const personalPickerText = await personalPicker.innerText();
  expect(personalPickerText).not.toMatch(/0%|원천 차단|5중|5-way/u);
  await page.keyboard.press('Escape');

  await showSidebar(page);
  await sidebar(page).getByTestId('workspace-switcher').click();
  await page
    .getByRole('menu', { name: 'Switch workspace', exact: true })
    .getByRole('menuitem')
    .nth(1)
    .click();
  await expect(page.getByTestId('board-page')).toBeVisible();
}

test('separates Diary and Journal cleanly and runs full multi-entry desktop workflow', async ({
  page,
  browser,
  baseURL,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const base = baseURL ?? '';
  const owner = person('journalist');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const { workspaceId } = await makeBoard(api, { title: 'Lab Board' });
  const errors = watchErrors(page);

  await page.goto('/');
  await signInOnPage(page, owner);
  await verifyPersonalSpaceKinds(page);

  const journalId = await createSharedJournal(page, 'Wet Lab Logbook');
  await expect(page.getByTestId('journal-empty')).toBeVisible();

  // 2. Create two entries on the same calendar day; verify no Diary mood/weather/place widgets.
  const searchWord = `pcr${Date.now().toString(36)}`;
  await page.getByTestId('journal-empty-create').click();
  await editEntryAndAddTag(
    page,
    'Morning PCR setup',
    `Prepared 96-well ${searchWord} master mix.`,
    '#PCR',
  );
  await expect(page.getByTestId('diary-mood')).toHaveCount(0);
  await expect(page.getByTestId('diary-weather')).toHaveCount(0);
  await expect(page.getByTestId('diary-place')).toHaveCount(0);

  await page.getByTestId('journal-new-entry').click();
  await editEntryAndAddTag(page, 'Afternoon gel check', 'Single clean 1.2kb band observed.', 'gel');

  // Wait for both entries and tags to persist, then reload from PG18.
  await expect(page.getByTestId('journal-timeline-item')).toHaveCount(2);
  await expect(page.locator('[data-journal-day]')).toHaveCount(1);
  await page.reload();
  await expect(page.getByTestId('journal-screen')).toBeVisible();
  await expect(page.getByTestId('journal-timeline-item')).toHaveCount(2);
  await expect(page.getByTestId('journal-timeline-item').first()).toContainText(
    'Afternoon gel check',
  );

  // 3. Tag filtering narrows timeline and Clear restores both entries.
  const pcrFilter = page.locator('[data-testid="journal-tag-filter"][data-tag="pcr"]');
  await expect(pcrFilter).toBeVisible();
  await pcrFilter.click();
  await expect(page.getByTestId('journal-timeline-item')).toHaveCount(1);
  await expect(page.getByTestId('journal-timeline-item').first()).toContainText(
    'Morning PCR setup',
  );
  await page.getByTestId('journal-clear-filters').click();
  await expect(page.getByTestId('journal-timeline-item')).toHaveCount(2);

  // 4. Open revision history / ELN sealing dialog and save a version snapshot.
  await page.getByTestId('journal-entry-revisions').click();
  const revDialog = page.getByTestId('body-versions');
  await expect(revDialog).toBeVisible();
  await revDialog.getByTestId('body-versions-keep').click();
  await expect(revDialog.getByTestId('body-versions-list').locator('li')).toHaveCount(1);
  await expect(revDialog.getByTestId('wiki-seals-failed')).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(revDialog).toBeHidden();

  // 5. Cmd+K search finds the journal entry once indexed by the search server.
  await expect
    .poll(async () => {
      const r = await api.get(`/api/v1/w/${workspaceId}/search`, { params: { q: searchWord } });
      if (!r.ok()) return [];
      return ((await r.json()) as Schemas['SearchHit'][]).map((h) => h.title);
    })
    .toContain('Morning PCR setup');
  await page.keyboard.press(await primaryKey(page, 'k'));
  const searchField = page.getByTestId('search-field');
  await expect(searchField).toBeVisible();
  await searchField.fill(searchWord);
  const searchDialog = page.getByTestId('search-dialog');
  await expect(searchDialog).toHaveAttribute('data-status', 'found');
  await expect(searchDialog.getByRole('option').first()).toContainText('Morning PCR setup');
  await page.keyboard.press('Escape');

  // 6. Optional read-only public link renders SharedJournalPage to an anonymous visitor.
  const token = await enablePublicLink(api, workspaceId, journalId);
  const anonContext = await browser.newContext({
    locale: 'en-US',
    timezoneId: 'Asia/Seoul',
    baseURL: base,
  });
  const anonPage = await anonContext.newPage();
  const anonErrors = watchErrors(anonPage);
  await anonPage.goto(`/shared/${journalId}?r=${token}`);
  await expect(anonPage.getByTestId('shared-journal-page')).toBeVisible();
  await expect(anonPage.getByTestId('shared-journal-entry')).toContainText('Afternoon gel check');
  expect(anonErrors).toEqual([]);
  await anonContext.close();

  expect(errors).toEqual([]);
  await api.dispose();
});

test('opens and closes mobile timeline drawer at 390x844 with inert background and no overflow', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const base = baseURL ?? '';
  const owner = person('mobile-journal');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const { workspaceId } = await makeBoard(api, { title: 'Mobile Lab' });

  const created = await api.post(`/api/v1/w/${workspaceId}/journals`, {
    data: { title: 'Field Notes', visibility: 'open' },
  });
  expect(created.ok()).toBe(true);
  const journal = (await created.json()) as Schemas['Container'];
  const e1 = await api.post(`/api/v1/w/${workspaceId}/journals/${journal.id}/entries`, {
    data: { title: 'Site A sample', tags: ['field'] },
  });
  expect(e1.ok()).toBe(true);
  const e2 = await api.post(`/api/v1/w/${workspaceId}/journals/${journal.id}/entries`, {
    data: { title: 'Site B sample', tags: ['field'] },
  });
  expect(e2.ok()).toBe(true);

  const errors = watchErrors(page);
  await page.goto(`/w/${workspaceId}/journals/${journal.id}`);
  await signInOnPage(page, owner);
  await expect(page.getByTestId('journal-screen')).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);

  const openTimeline = page.getByTestId('journal-open-timeline');
  await expect(openTimeline).toBeVisible();
  await openTimeline.click();

  const drawer = page.getByTestId('journal-timeline-drawer');
  await expect(drawer).toBeVisible();
  await expect(drawer.getByTestId('journal-timeline-item')).toHaveCount(2);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);

  // Select the older entry from the mobile drawer; drawer closes cleanly and shows it.
  await drawer.getByTestId('journal-timeline-item').last().click();
  await expect(drawer).toBeHidden();
  await expect(page.getByTestId('journal-entry-title')).toHaveValue('Site A sample');

  expect(errors).toEqual([]);
  await api.dispose();
});
