/**
 * Live end-to-end verification of the Zotero bootstrap plugin settings download section
 * and server download endpoints (`/downloads/zotero/fvoci.xpi` and `updates.json`).
 */
import { createHash } from 'node:crypto';

import { expect, request, test } from '@playwright/test';

import { person, register, signInOnPage, watchErrors } from './support.ts';

test.use({ locale: 'en-US' });

test('serves Zotero plugin download and matching updates.json from Account Settings', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const who = person('zotero');
  await register(base, who);
  const errors = watchErrors(page);

  await page.goto('/');
  await signInOnPage(page, who);
  await page.getByTestId('open-settings').click();

  const dialog = page.getByTestId('settings-dialog');
  const section = dialog.getByTestId('zotero-plugin');
  await section.scrollIntoViewIfNeeded();
  await expect(section).toBeVisible();

  const downloadLink = section.getByTestId('zotero-plugin-download');
  const xpiHref = await downloadLink.getAttribute('href');
  expect(xpiHref).toBe(`${base}/downloads/zotero/fvoci.xpi`);
  expect(await downloadLink.getAttribute('download')).toBe('fvoci.xpi');
  expect((await section.getByTestId('zotero-plugin-server-url').textContent())?.trim()).toBe(base);

  // Reveal progressive disclosure to read updates.json URL.
  await section.locator('details summary').click();
  const updatesUrl = (await section.getByTestId('zotero-plugin-updates-url').textContent())?.trim();
  expect(updatesUrl).toBe(`${base}/downloads/zotero/updates.json`);

  // Verify the live server serves matching bytes and SHA-256 hash.
  const anon = await request.newContext();
  try {
    const xpiResp = await anon.get(xpiHref ?? '');
    expect(xpiResp.status()).toBe(200);
    expect(xpiResp.headers()['content-type']).toContain('application/x-xpinstall');
    expect(xpiResp.headers()['content-disposition']).toContain('filename="fvoci.xpi"');
    const xpiBytes = await xpiResp.body();
    expect(xpiBytes.subarray(0, 2).toString('ascii')).toBe('PK');
    const sha256 = createHash('sha256').update(xpiBytes).digest('hex');

    const updatesResp = await anon.get(updatesUrl ?? '');
    expect(updatesResp.status()).toBe(200);
    const updates = (await updatesResp.json()) as {
      addons: Record<
        string,
        {
          updates: {
            update_hash: string;
            update_link: string;
            applications: { zotero: { strict_min_version: string; strict_max_version: string } };
          }[];
        }
      >;
    };
    const entry = updates.addons['fvoci@fvoci.dev']?.updates[0];
    expect(entry?.update_hash).toBe(`sha256:${sha256}`);
    expect(entry?.update_link).toBe(`${base}/downloads/zotero/fvoci.xpi`);
    expect(entry?.applications.zotero.strict_min_version).toBe('10.0');
    expect(entry?.applications.zotero.strict_max_version).toBe('11.*');
  } finally {
    await anon.dispose();
  }

  expect(errors).toEqual([]);
});
