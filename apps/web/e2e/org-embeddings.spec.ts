/**
 * Organization embedding settings on the memory backend (runs on Chromium and WebKit):
 * opening the organization screen shows "Search by meaning", switching providers or
 * custom endpoints clears any pending key so credentials are never rebound silently,
 * saving a custom provider stores only the masked hint, and testing reports the outcome.
 */
import { expect, test } from '@playwright/test';

import { openApp, showSidebar, sidebar } from './shell.support.ts';
import { goInside } from './wiki.support.ts';

test('an administrator configures embedding settings and pending keys clear on destination change', async ({
  page,
}) => {
  await openApp(page, '/?org=1');
  await showSidebar(page);
  const href = (await sidebar(page).getByTestId('open-organization').getAttribute('href')) ?? '';
  expect(href).toMatch(/^\/org\//);
  await goInside(page, href);

  const section = page.getByTestId('org-embeddings');
  await expect(section).toBeVisible();
  await expect(section.getByTestId('org-embeddings-serving')).toBeVisible();

  const provider = section.getByTestId('org-embeddings-provider');
  await provider.selectOption('openai');
  const keyField = section.getByTestId('org-embeddings-key');
  await keyField.fill('sk-pending-openai-secret-123456');

  // Switching provider must clear the pending key so it cannot be sent to Custom.
  await provider.selectOption('custom');
  await expect(keyField).toHaveValue('');

  const endpoint = section.getByTestId('org-embeddings-endpoint');
  await endpoint.fill('https://embed-a.example.org/v1/embeddings');
  await keyField.fill('sk-custom-key-0123456789abcd');
  // Changing the custom endpoint must clear the pending key too.
  await endpoint.fill('https://embed-b.example.org/v1/embeddings');
  await expect(keyField).toHaveValue('');

  await keyField.fill('sk-custom-key-0123456789abcd');
  await section.getByTestId('org-embeddings-model').fill('bge-m3');
  await section.getByTestId('org-embeddings-save').click();

  await expect(section.getByTestId('org-embeddings-key-state')).toContainText('…abcd');
  await expect(keyField).toHaveValue('');
  await expect(page.locator('body')).not.toContainText('sk-custom-key-0123456789abcd');

  await section.getByTestId('org-embeddings-test').click();
  await expect(section.getByTestId('org-embeddings-notice')).toContainText('custom:bge-m3@1024');
});
