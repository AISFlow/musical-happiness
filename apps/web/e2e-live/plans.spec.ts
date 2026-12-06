/**
 * The plans of the organizations on the real server: the person who runs it sets the
 * organization's plan in `/admin`, after confirming their password, with a reason (the
 * alpha's toggle puts it on TEAM); the server records the setting, and the
 * organization's page shows its administrators the plan, and that this server bounds
 * nobody by it (the test server leaves `entitlements` off). The plan goes back to
 * FREE at the end, whatever came of the test.
 */
import { expect, test } from '@playwright/test';

import { ADMIN, signedIn, signInOnPage, type Schemas } from './support.ts';

test.use({ locale: 'en-US' });

test('the operator sets the plan and the administrators read it', async ({ page, baseURL }) => {
  const api = await signedIn(baseURL ?? '', ADMIN);
  const organizations = (await (
    await api.get('/api/v1/users/me/organizations')
  ).json()) as Schemas['UserOrganization'][];
  const org = organizations.find((one) => one.role === 'admin');
  if (!org) throw new Error('the administrator administers an organization');

  await page.goto('/');
  await signInOnPage(page, ADMIN);
  await page.goto('/admin');
  await page.getByTestId('operator-step-up-password').fill(ADMIN.password);
  await page.getByTestId('operator-step-up-submit').click();
  await page.getByTestId('operator-tab-plans').click();
  let restoredStatus: string | undefined;
  try {
    await page.getByTestId('operator-plans-org').fill(org.id);
    await page.getByTestId('operator-plans-read').click();
    const plan = page.getByTestId('operator-plan');
    await expect(plan.getByTestId('operator-plan-tier-shown')).toHaveText('Free');
    await expect(plan).toContainText(org.name);

    await plan.getByTestId('operator-plan-alpha').click();
    await expect(plan.getByTestId('operator-plan-tier')).toBeDisabled();
    await plan.getByTestId('operator-plan-reason').fill('Alpha early adopter');
    await plan.getByTestId('operator-plan-save').click();
    await expect(plan.getByTestId('operator-plan-saved')).toBeVisible();
    await expect(plan.getByTestId('operator-plan-tier-shown')).toHaveText('Team');
    await expect(plan.getByTestId('operator-plan-last-set')).toContainText('Alpha early adopter');

    const audit = (await (
      await page.request.get('/api/v1/operator/registers/audit')
    ).json()) as Schemas['OperatorAuditPage'];
    const grants = audit.entries.filter((entry) => entry.action === 'grant_entitlements');
    expect(grants.map((entry) => [entry.targetOrgId, entry.outcome, entry.reason])).toContainEqual([
      org.id,
      'succeeded',
      'Alpha early adopter',
    ]);

    await page.goto(`/org/${org.id}`);
    const usage = page.getByTestId('org-usage');
    await expect(usage.getByTestId('org-usage-tier')).toHaveText('Plan: Team');
    await expect(usage.getByTestId('org-usage-not-enforced')).toBeVisible();
    await expect(usage.getByTestId('org-usage-resets')).toContainText('start anew');
  } finally {
    // Back to FREE whatever came of it; checked after, so as not to hide what failed.
    const free: Schemas['EntitlementGrantRequest'] = {
      tier: 'free',
      alphaEarlyAdopter: false,
      reason: 'the end of the test of the plans',
    };
    const restored = await page.request.put(`/api/v1/operator/orgs/${org.id}/entitlements`, {
      data: free,
      // As the app sends every request that changes something.
      headers: { 'X-Requested-With': 'XMLHttpRequest' },
    });
    restoredStatus = `${restored.status()} ${await restored.text()}`;
  }
  expect(restoredStatus).toMatch(/^200 /);
});
