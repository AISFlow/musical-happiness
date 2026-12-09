/**
 * The secret accounting data module on the real server, against the tests' fake
 * accounting data service (`tools/fake-accounting.ts`, synthetic data only). Off, its
 * page and API are no route and the sidebar names nothing. The operator turns it on in
 * `/admin` (password confirmed, a reason); a member then opens "Accounting Data" from the
 * sidebar: the release, the service's curated views as presets and its dictionary on the
 * left; a preset previewed with its usage class, a provenance value traced on the right,
 * licensed data refused until allowed, the spec sent as TOML, the extraction saved to a
 * board card as CSV, and the rows handed to the academic studio. The workbench holds at
 * 1920 × 1080, 2560 × 1440, 1280 × 800 (three panes side by side) and 390 × 844 (one
 * column, nothing wider than the screen). The module is off again at the end, whatever
 * came of the test.
 */
import { expect, test, type APIResponse, type Page } from '@playwright/test';

import {
  ADMIN,
  boardPath,
  makeBoard,
  shot,
  signedIn,
  signInOnPage,
  uniqueName,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US' });
test.describe.configure({ timeout: 240_000 });

const VIEWPORTS = [
  { width: 1920, height: 1080 },
  { width: 2560, height: 1440 },
  { width: 1280, height: 800 },
  { width: 390, height: 844 },
] as const;

const PRESETS = [
  '기업-연도 패널',
  '정기보고서 재무 패널',
  '외부감사·KAM·내부회계',
  'MD&A 정량 일관성',
];

/** A problem answered, without what names the one request (`instance`, `requestId`). */
async function said(answer: APIResponse): Promise<Record<string, unknown>> {
  const {
    instance: _instance,
    requestId: _requestId,
    ...rest
  } = (await answer.json()) as Record<string, unknown>;
  return rest;
}

/** Switches the module of `orgId` in the plans tab of `/admin`, the password confirmed there. */
async function switchModule(page: Page, orgId: string, on: boolean): Promise<void> {
  await page.goto('/admin');
  const password = page.getByTestId('operator-step-up-password');
  const tab = page.getByTestId('operator-tab-plans');
  await expect(password.or(tab).first()).toBeVisible();
  if (await password.isVisible()) {
    await password.fill(ADMIN.password);
    await page.getByTestId('operator-step-up-submit').click();
  }
  await tab.click();
  await page.getByTestId('operator-plans-org').fill(orgId);
  await page.getByTestId('operator-plans-read').click();
  const form = page.getByTestId('operator-secret-modules');
  const toggle = form.getByTestId('operator-secret-accounting');
  if ((await toggle.getAttribute('aria-checked')) !== String(on)) await toggle.click();
  await form.getByTestId('operator-secret-reason').fill(on ? 'Research pilot' : 'Pilot over');
  await form.getByTestId('operator-secret-save').click();
  await expect(form.getByTestId('operator-secret-saved')).toHaveText(
    on ? 'The accounting data module is on.' : 'The accounting data module is off.',
  );
}

/** Where each pane of the workbench is, and whether anything is wider than the screen. */
const layout = (page: Page) =>
  page.evaluate(() => {
    const box = (testId: string) => {
      const found = document.querySelector(`[data-testid="${testId}"]`)?.getBoundingClientRect();
      return found ? { x: found.x, y: found.y, right: found.right } : undefined;
    };
    return {
      catalog: box('accounting-release'),
      centre: box('accounting-preview'),
      lineage: box('accounting-lineage'),
      overflow: document.documentElement.scrollWidth > window.innerWidth,
    };
  });

test('the operator turns the module on, and a member extracts, traces, saves and hands on', async ({
  page,
  baseURL,
}) => {
  const api = await signedIn(baseURL ?? '', ADMIN);
  const organizations = (await (
    await api.get('/api/v1/users/me/organizations')
  ).json()) as Schemas['UserOrganization'][];
  const org = organizations.find((one) => one.role === 'admin');
  const workspaces = (await (
    await api.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  const shared = workspaces.find((one) => one.kind === 'shared' && one.orgId === org?.id);
  if (!shared) throw new Error('the administrator works in their organization');
  const route = `/api/v1/w/${shared.id}/accounting-data`;
  const unknown = await api.get(`${route}/no-such-route`);
  const off = await api.get(`${route}/status`);
  expect(off.status()).toBe(404);
  expect(await said(off)).toEqual(await said(unknown));
  const board = await makeBoard(api, {
    title: uniqueName('Accounting extracts'),
    workspaceId: shared.id,
  });
  // A page of the organization's workspace, whose sidebar would name the module.
  const inside = boardPath(board);

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(inside);
  await signInOnPage(page, ADMIN);
  await expect(page.getByTestId('board-page')).toBeVisible();
  await expect(page.getByTestId('open-accounting-data')).toHaveCount(0);
  await page.goto(`/w/${shared.id}/accounting-data`);
  await expect(page.getByTestId('not-found')).toBeVisible();

  await switchModule(page, shared.orgId, true);
  try {
    await page.goto(inside);
    await page.getByTestId('open-accounting-data').click();
    await expect(page).toHaveURL(new RegExp(`/w/${shared.id}/accounting-data$`));
    const release = page.getByTestId('accounting-release');
    await expect(release).toContainText('Release rel-synthetic-1');
    const presets = page.getByTestId('accounting-preset');
    await expect(presets).toHaveCount(4);
    for (const name of PRESETS) await expect(presets.filter({ hasText: name })).toHaveCount(1);

    await presets.filter({ hasText: PRESETS[0] }).click();
    await expect(page.getByTestId('accounting-chosen').getByRole('listitem')).toHaveCount(2);
    await page.getByTestId('accounting-preview-run').click();
    await expect(page.getByTestId('accounting-preview-count')).toHaveText(
      '36 rows shown · 36 matched',
    );
    await expect(page.getByTestId('accounting-license-class')).toHaveText('public_demo');
    await page.getByTestId('accounting-trace').first().click();
    await expect(page.getByTestId('accounting-lineage-snippet')).toContainText('obs-E001-2021');

    // Licensed data comes only when the reader says they checked its usage class.
    await page.getByTestId('accounting-dictionary-search').fill('licensed');
    await page.locator('[data-variable="v_licensed"]').click();
    await page.getByTestId('accounting-preview-run').click();
    await expect(page.getByTestId('accounting-preview-problem')).toContainText(
      'The extraction has licensed data.',
    );
    await page.getByTestId('accounting-allow-licensed').click();
    await page.getByTestId('accounting-preview-run').click();
    await expect(page.getByTestId('accounting-license-class')).toHaveText('mixed');
    await page.locator('[data-variable="v_licensed"]').click();
    await page.getByTestId('accounting-allow-licensed').click();

    // The spec as TOML is what is sent, once edited as such.
    await page.getByTestId('accounting-spec-toml').click();
    await expect(page.getByTestId('accounting-toml')).toHaveValue(
      /^variables = \["v_alpha", "v_beta"\]\ncurated_view = "panel_entity_period"\n/,
    );
    await page.getByTestId('accounting-preview-run').click();
    await expect(page.getByTestId('accounting-license-class')).toHaveText('public_demo');

    await layoutHolds(page);

    // Saved to a board's new card, as CSV.
    const save = page.getByTestId('accounting-export');
    await save.getByTestId('accounting-export-board').selectOption(board.boardId);
    await save.getByTestId('accounting-export-name').fill('pilot-extract');
    await save.getByTestId('accounting-export-csv').click();
    await expect(save.getByTestId('accounting-exported')).toContainText(
      'Saved pilot-extract.csv (36 rows).',
    );

    // The rows go to the academic studio as a dataset of its own.
    await page.getByTestId('accounting-open-academic').click();
    const studio = page.getByTestId('academic-studio');
    await expect(studio).toBeVisible();
    await studio.getByRole('tab', { name: 'Data' }).click();
    await expect(studio.getByTestId('academic-data-summary')).toContainText(
      'accounting-5e5e5e5e5e5e.csv',
    );
    await page.keyboard.press('Escape');
    await expect(studio).toHaveCount(0);

    await save.getByRole('link', { name: 'Open the card' }).click();
    await expect(page.getByTestId('card-dialog')).toContainText('pilot-extract.csv');
  } finally {
    await switchModule(page, shared.orgId, false);
  }
  await page.goto(inside);
  await expect(page.getByTestId('board-page')).toBeVisible();
  await expect(page.getByTestId('open-accounting-data')).toHaveCount(0);
  expect((await api.get(`${route}/status`)).status()).toBe(404);
});

/** At each size, the panes stand as the width allows, and nothing is wider than the screen. */
async function layoutHolds(page: Page): Promise<void> {
  for (const size of VIEWPORTS) {
    await page.setViewportSize(size);
    await expect
      .poll(async () => (await layout(page)).overflow, { message: `${String(size.width)} wide` })
      .toBe(false);
    const { catalog, centre, lineage } = await layout(page);
    if (!catalog || !centre || !lineage) throw new Error('three panes');
    if (size.width >= 1280) {
      // Side by side: the dictionary, the spec and preview, the lineage.
      expect(catalog.right).toBeLessThanOrEqual(centre.x);
      expect(centre.right).toBeLessThanOrEqual(lineage.x);
    } else {
      // One column, the spec first: every pane as wide as the screen at most.
      for (const pane of [catalog, centre, lineage]) {
        expect(pane.x).toBeGreaterThanOrEqual(0);
        expect(pane.right).toBeLessThanOrEqual(size.width);
      }
    }
    await shot(page, `accounting-data-${String(size.width)}`);
  }
  await page.setViewportSize({ width: 1280, height: 800 });
}
