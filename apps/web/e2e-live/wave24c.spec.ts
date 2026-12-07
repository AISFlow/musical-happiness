/**
 * Wave 24C end-to-end against the real server + PostgreSQL + fake SMTP:
 * - Organization usage view: meters, API-driven tier table, member isolation (404)
 * - EDU self-service: verified owner submits academic address -> fake SMTP `/confirm-email?edu=1#...`
 *   -> browser confirmation upgrades FREE -> EDU (restored to FREE in `finally`)
 * - "Powered by fvoci" badge on `/forms/{token}`: `Referrer-Policy: no-referrer` header,
 *   plain `rel="noopener"` + `referrerpolicy="no-referrer"` link, no `tier` in public JSON,
 *   and org `hideFormBadge` toggle hides/restores it
 * - Org audit-log NDJSON export button downloads valid JSON Lines and records `org_audit_exported`
 * - `/admin` Product Stats tab renders the de-identified 30-day statistics table cleanly
 */
import { expect, test } from '@playwright/test';

import {
  ADMIN,
  inbox,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US' });

async function waitForEduLink(baseURL: string, recipient: string): Promise<string> {
  let link: string | undefined;
  await expect
    .poll(
      async () => {
        const messages = await inbox(baseURL);
        const match = messages
          .filter(
            (msg) => msg.recipient === recipient && msg.decoded.includes('/confirm-email?edu=1#'),
          )
          .at(-1);
        link = match?.decoded
          .split(/\r?\n/)
          .find((line) => line.startsWith('http') && line.includes('/confirm-email?edu=1#'))
          ?.trim();
        return link ?? '';
      },
      { timeout: 15_000, intervals: [150, 300, 500] },
    )
    .toContain('/confirm-email?edu=1#');
  if (!link) throw new Error('EDU verification link did not arrive');
  return link;
}

test('Wave 24C: usage, EDU self-service, form badge, audit export, and operator product stats', async ({
  page,
  browser,
  baseURL,
}) => {
  const url = baseURL ?? '';
  const errors = watchErrors(page);
  const api = await signedIn(url, ADMIN);
  const me = (await (await api.get('/api/v1/users/me')).json()) as Schemas['Me'];
  const orgs = (await (
    await api.get('/api/v1/users/me/organizations')
  ).json()) as Schemas['UserOrganization'][];
  const org = orgs.find((one) => one.role === 'admin');
  if (!org) throw new Error('expected admin organization');
  const workspaces = (await (
    await api.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  const sharedWs = workspaces.find((ws) => ws.kind === 'shared');
  if (!sharedWs) throw new Error('expected shared workspace');

  // Verify member isolation: a plain member gets 404 on org usage and audit export.
  const member = person('w24c-member');
  await register(url, member);
  const memberApi = await signedIn(url, member);
  expect((await memberApi.get(`/api/v1/org/${org.id}/usage`)).status()).toBe(404);
  expect((await memberApi.get(`/api/v1/org/${org.id}/audit/export`)).status()).toBe(404);
  await memberApi.dispose();

  // Create a public intake form on a board in the shared workspace.
  const madeBoard = await api.post(`/api/v1/w/${sharedWs.id}/boards`, {
    data: {
      visibility: 'open',
      title: 'Wave 24C Badge Board',
      cardProperties: [{ id: 'notes', name: 'Notes', type: 'text', options: [] }],
      firstView: {
        title: 'All',
        viewType: 'board',
        fields: {
          viewType: 'board',
          groupBy: '',
          visibleGroups: [''],
          hiddenGroups: [],
          collapsedGroups: [],
          sort: [],
          shownProperties: [],
          filter: { operation: 'and', filters: [] },
        },
      },
    },
  });
  expect(madeBoard.ok()).toBe(true);
  const board = (await madeBoard.json()) as Schemas['Container'];
  const madeForm = await api.post(`/api/v1/w/${sharedWs.id}/boards/${board.id}/forms`, {
    data: {
      title: 'Badge Check Form',
      description: 'Testing Powered by fvoci',
      fields: [{ propertyId: 'notes', label: 'Notes', helpText: '', required: false }],
    },
  });
  expect(madeForm.ok()).toBe(true);
  const form = (await madeForm.json()) as Schemas['BoardForm'];
  await api.dispose();

  await page.goto('/');
  await signInOnPage(page, ADMIN);

  // Step up on `/admin`, verify ADMIN's account email, and verify Product Stats tab renders.
  await page.goto('/admin');
  await page.getByTestId('operator-step-up-password').fill(ADMIN.password);
  await page.getByTestId('operator-step-up-submit').click();
  await expect(page.getByTestId('operator-tab-stats')).toBeVisible();
  await page.getByTestId('operator-tab-stats').click();
  await expect(page.getByTestId('operator-stats-tab')).toBeVisible();
  await expect(page.getByTestId('operator-stats-table')).toBeVisible();

  const verifiedResp = await page.request.post(`/api/v1/operator/users/${me.id}/verify-email`, {
    data: { reason: 'Wave 24C E2E EDU owner prerequisite' },
    headers: { 'X-Requested-With': 'XMLHttpRequest' },
  });
  expect(verifiedResp.status()).toBe(204);

  try {
    // 1. Org usage meters, API tier rows, and EDU self-service via fake SMTP.
    await page.goto(`/org/${org.id}`);
    const usage = page.getByTestId('org-usage');
    await expect(usage.getByTestId('org-usage-tier')).toHaveText('Plan: Free');
    await expect(usage.getByTestId('org-usage-meter-members')).toBeVisible();
    await expect(usage.getByTestId('org-usage-meter-storage')).toBeVisible();
    await expect(usage.getByTestId('org-usage-meter-forms')).toBeVisible();
    await expect(usage.getByTestId('org-usage-meter-mail')).toBeVisible();
    await expect(usage.getByTestId('org-usage-tiers')).toContainText('Education');
    await expect(usage.getByTestId('org-usage-tiers')).toContainText('Enterprise');

    // Invalid academic domain refused in UI.
    await usage.getByTestId('org-edu-email').fill('evil@attacker.edu.com');
    await usage.getByTestId('org-edu-submit').click();
    await expect(usage.getByTestId('org-edu-problem')).toBeVisible();

    // Qualifying academic address sends link through fake SMTP.
    const scholar = `scholar-${Date.now().toString(36)}@snu.ac.kr`;
    await usage.getByTestId('org-edu-email').fill(scholar);
    await usage.getByTestId('org-edu-submit').click();
    await expect(usage.getByTestId('org-edu-sent')).toBeVisible();

    const confirmUrl = await waitForEduLink(url, scholar);
    const anon = await browser.newContext({ locale: 'en-US' });
    const confirmPage = await anon.newPage();
    await confirmPage.goto(confirmUrl);
    await confirmPage.getByTestId('confirm-email-submit').click();
    await expect(confirmPage.getByTestId('confirm-email-done')).toContainText(
      'Education verification complete',
    );
    await anon.close();

    await page.reload();
    await expect(page.getByTestId('org-usage-tier')).toHaveText('Plan: Education');
    await expect(page.getByTestId('org-edu-verified')).toBeVisible();

    // 2. Public form `/forms/{token}`: Referrer-Policy header, badge link, no tier in JSON, toggle hide.
    const publicCtx = await browser.newContext({ locale: 'en-US' });
    const formPage = await publicCtx.newPage();
    const docResp = await formPage.goto(`${url}/forms/${form.token}`);
    expect(docResp?.headers()['referrer-policy']).toBe('no-referrer');
    const badge = formPage.getByTestId('form-powered-by');
    await expect(badge).toBeVisible();
    await expect(badge).toHaveText('Powered by fvoci');
    await expect(badge).toHaveAttribute('rel', 'noopener');
    await expect(badge).toHaveAttribute('referrerpolicy', 'no-referrer');
    const badgeHref = await badge.getAttribute('href');
    expect(badgeHref).toMatch(/^https:\/\/[^?#]+$/);

    const publicJson = (await (
      await publicCtx.request.get(`${url}/api/v1/forms/${form.token}`)
    ).json()) as Record<string, unknown>;
    expect(publicJson.showBadge).toBe(true);
    expect('tier' in publicJson).toBe(false);

    // Toggle hideFormBadge ON in OrgPolicy -> badge disappears on `/forms/{token}`.
    const [hideBadgeResp] = await Promise.all([
      page.waitForResponse(
        (resp) =>
          resp.url().endsWith(`/api/v1/org/${org.id}`) && resp.request().method() === 'PATCH',
      ),
      page.getByTestId('org-hide-form-badge').click(),
    ]);
    expect(hideBadgeResp.ok()).toBe(true);
    await expect(page.getByTestId('org-hide-form-badge')).toHaveAttribute('aria-checked', 'true');
    await formPage.reload();
    await expect(formPage.getByRole('heading', { name: 'Badge Check Form' })).toBeVisible();
    await expect(formPage.getByTestId('form-powered-by')).toHaveCount(0);
    await publicCtx.close();

    // 3. Audit-log export downloads NDJSON and records `org_audit_exported`.
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('org-audit-export').click(),
    ]);
    expect(download.suggestedFilename()).toMatch(/^audit-log-.*\.jsonl$/);
    const stream = await download.createReadStream();
    const chunks: Buffer[] = [];
    for await (const chunk of stream) chunks.push(chunk as Buffer);
    const exportedLines = Buffer.concat(chunks)
      .toString('utf8')
      .trim()
      .split('\n')
      .map((line) => JSON.parse(line) as { action: string });
    expect(exportedLines.some((row) => row.action === 'org_audit_exported')).toBe(true);
    await expect(
      page.getByTestId('org-records').locator('[data-action="org_audit_exported"]').first(),
    ).toBeVisible();
  } finally {
    // Restore org settings & plan back to defaults for subsequent tests sharing this server.
    await page.request.patch(`/api/v1/org/${org.id}`, {
      data: { hideFormBadge: false },
      headers: { 'X-Requested-With': 'XMLHttpRequest' },
    });
    await page.request.put(`/api/v1/operator/orgs/${org.id}/entitlements`, {
      data: { tier: 'free', alphaEarlyAdopter: false, reason: 'restore after Wave 24C E2E' },
      headers: { 'X-Requested-With': 'XMLHttpRequest' },
    });
  }

  expect(errors).toEqual([]);
});
