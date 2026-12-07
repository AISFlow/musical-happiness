/**
 * The plans of the organizations on the in-memory backend: the operator, after
 * confirming their password, reads the plan of the organization by its ID in the plans
 * tab of `/admin`, puts it on TEAM with the alpha's toggle and a reason, and its
 * administrators then read TEAM on the organization's page, with the line that this
 * server bounds nobody by a plan. On a phone too.
 */
import { expect, test } from '@playwright/test';

import { openApp, showSidebar, sidebar } from './shell.support.ts';
import { goInside } from './wiki.support.ts';

test('the operator puts an organization on TEAM and its administrators read it', async ({
  page,
}) => {
  await openApp(page, '/?org=1');
  await showSidebar(page);
  const orgLink = sidebar(page).getByTestId('open-organization');
  const href = (await orgLink.getAttribute('href')) ?? '';
  const orgId = href.replace(/^\/org\//, '');
  expect(orgId).not.toBe('');

  await goInside(page, '/admin');
  await page.getByTestId('operator-step-up-password').fill('operator-pass-1234');
  await page.getByTestId('operator-step-up-submit').click();
  await expect(page.getByTestId('operator-overview-tab')).toBeVisible();
  await page.getByTestId('operator-tab-plans').click();

  await page.getByTestId('operator-plans-read').click();
  await expect(page.getByTestId('operator-plans-problem')).toHaveText('Enter an organization ID.');
  await page.getByTestId('operator-plans-org').fill('00000000-0000-7000-8000-00000000dead');
  await page.getByTestId('operator-plans-read').click();
  await expect(page.getByTestId('operator-plans-problem')).toHaveText(
    'No shared organization has this ID.',
  );

  await page.getByTestId('operator-plans-org').fill(orgId);
  await page.getByTestId('operator-plans-read').click();
  const plan = page.getByTestId('operator-plan');
  await expect(plan.getByTestId('operator-plan-tier-shown')).toHaveText('Free');
  await expect(plan.getByTestId('operator-plan-last-set')).toHaveText('On the plan it started on.');

  await plan.getByTestId('operator-plan-maxMembers').fill('0');
  await plan.getByTestId('operator-plan-reason').fill('Alpha early adopter');
  await plan.getByTestId('operator-plan-save').click();
  await expect(plan.getByTestId('operator-plan-problem')).toContainText('Check the overrides');

  await plan.getByTestId('operator-plan-maxMembers').fill('80');
  await plan.getByTestId('operator-plan-alpha').click();
  await expect(plan.getByTestId('operator-plan-tier')).toHaveValue('team');
  await expect(
    plan.locator('[data-testid="operator-plan-tier"] option[value="free"]'),
  ).toBeDisabled();
  await plan.getByTestId('operator-plan-save').click();
  await expect(plan.getByTestId('operator-plan-saved')).toBeVisible();
  await expect(plan.getByTestId('operator-plan-tier-shown')).toHaveText('Team');
  await expect(plan.getByTestId('operator-plan-last-set')).toContainText('Alpha early adopter');
  await expect(plan).toContainText('80');

  await goInside(page, href);
  const usage = page.getByTestId('org-usage');
  await expect(usage.getByTestId('org-usage-tier')).toHaveText('Plan: Team');
  await expect(usage.getByTestId('org-usage-billing')).toContainText('Flat-rate');
  await expect(usage.getByTestId('org-plan-calculator')).toBeVisible();
  // Off, as the memory backend is, a plan bounds nobody: its own limits are not shown.
  await expect(usage.getByTestId('org-usage-not-enforced')).toBeVisible();
  await expect(usage).not.toContainText('of 80');
  await expect(usage).toContainText('No limit');
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow).toBe(0);
});
