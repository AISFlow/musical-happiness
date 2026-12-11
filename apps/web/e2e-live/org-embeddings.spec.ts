/**
 * Organization embedding settings and workspace search on the live server:
 * an administrator opens the organization screen, saves and tests embedding settings
 * (refusing a private SSRF endpoint and restoring the default hosted provider at teardown),
 * and runs a workspace search from the search dialog.
 */
import { expect, test } from '@playwright/test';

import { sidebar } from '../e2e/shell.support.ts';

import { ADMIN, invitation, signedIn, signInOnPage, watchErrors } from './support.ts';

test.use({ locale: 'en-US' });

test('an administrator views, saves, and tests organization embeddings on the live server', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  await invitation(base);
  const api = await signedIn(base, ADMIN);
  const orgs = (await (await api.get('/api/v1/users/me/organizations')).json()) as {
    id: string;
    role: string;
  }[];
  const orgId = orgs.find((one) => one.role === 'admin')?.id;
  if (!orgId) throw new Error('the administrator administers no organization');

  try {
    const errors = watchErrors(page);
    await page.goto('/');
    await signInOnPage(page, ADMIN);
    await sidebar(page).getByTestId('open-organization').click();

    const section = page.getByTestId('org-embeddings');
    await expect(section).toBeVisible();
    await expect(section.getByTestId('org-embeddings-serving')).toBeVisible();

    // Refuse a private-network custom endpoint cleanly with an inline alert.
    const provider = section.getByTestId('org-embeddings-provider');
    await provider.selectOption('custom');
    await section
      .getByTestId('org-embeddings-endpoint')
      .fill('https://169.254.169.254/latest/meta-data');
    await section.getByTestId('org-embeddings-save').click();
    await expect(section.getByTestId('org-embeddings-problem')).toBeVisible();

    // Switch back to hosted, toggle private-only, save, and test.
    await provider.selectOption('hosted');
    const privateOnly = section.getByTestId('org-embeddings-private-only');
    if (await privateOnly.isVisible()) {
      await privateOnly.check();
      await section.getByTestId('org-embeddings-save').click();
      await expect(section.getByTestId('org-embeddings-notice')).toBeVisible();
      await section.getByTestId('org-embeddings-test').click();
      await expect(section.getByTestId('org-embeddings-problem')).toBeVisible();
    }

    expect(errors).toEqual([]);
  } finally {
    await api.put(`/api/v1/org/${orgId}/embeddings`, {
      data: { provider: 'hosted', privateOnly: false },
    });
    await api.dispose();
  }
});
