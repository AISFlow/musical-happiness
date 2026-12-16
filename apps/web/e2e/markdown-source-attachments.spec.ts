/**
 * CommonMark image and file attachments in the Markdown source editor
 * (`MarkdownSourceEditor.svelte`, `attachments-markdown.ts`): uploading an image
 * and a PDF into a wiki page and switching to Markdown source renders real
 * `![...](attachments/...)` and `[...](attachments/...)` links (zero `%%fvoci:0%%`),
 * allows editing image alt text and adding a bare-filename image reference, and
 * commits every attachment intact back into the rich editor.
 */
import { expect, test } from '@playwright/test';

import { openApp } from './shell.support.ts';
import { nameThePage, newWiki, pageBody } from './wiki.support.ts';

// Minimal valid 1x1 transparent PNG.
const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=',
  'base64',
);
const PDF = Buffer.from('%PDF-1.4\n% markdown attachments\n%%EOF\n');

test('uploads image and PDF, edits alt and adds bare-filename image in Markdown source, and commits back to rich editor', async ({
  page,
}) => {
  await openApp(page);
  await newWiki(page, 'Attachments');
  await page.getByTestId('wiki-first-page').click();
  await nameThePage(page, 'Gallery');
  await expect(page.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');

  const body = pageBody(page);
  await body.click();
  await page.keyboard.type('/file');
  const menu = page.locator('[data-suggestions="slash"]');
  await expect(menu.getByRole('option')).toHaveText(['File or image']);
  const [chooser] = await Promise.all([
    page.waitForEvent('filechooser'),
    page.keyboard.press('Enter'),
  ]);
  await chooser.setFiles([
    { name: 'photo.png', mimeType: 'image/png', buffer: PNG },
    { name: '오사카 첫날.png', mimeType: 'image/png', buffer: PNG },
    { name: 'itinerary.pdf', mimeType: 'application/pdf', buffer: PDF },
  ]);

  const pageBodyEl = page.getByTestId('page-body');
  await expect(pageBodyEl.locator('img[data-file-id]')).toHaveCount(2);
  await expect(pageBodyEl.locator('[data-file-block]')).toHaveCount(1);
  await expect(pageBodyEl.locator('[data-file-block] .doc-file-name')).toHaveText('itinerary.pdf');

  // Blur the editor so the Transfers toast is visible on narrow viewports too, then dismiss it
  // before clicking `body-mode-source` so it cannot intercept the click on mobile WebKit.
  await body.evaluate((el) => {
    (el as HTMLElement).blur();
  });
  const closeTransfers = page.getByTestId('transfers').locator('[data-close]').first();
  await expect(closeTransfers).toBeVisible();
  await closeTransfers.click();
  await expect(page.getByTestId('transfers').locator('[data-transfer-group]')).toHaveCount(0);

  // Switch to Markdown source and verify standard CommonMark attachment syntax with zero placeholder tokens.
  await pageBodyEl.getByTestId('body-mode-source').click();
  const area = pageBodyEl.getByTestId('markdown-source');
  await expect(area).toBeVisible();
  const initial = await area.inputValue();
  expect(initial).not.toContain('%%fvoci:');
  expect(initial).toContain('![](attachments/photo.png)');
  expect(initial).toContain('![](<attachments/오사카 첫날.png>)');
  expect(initial).toContain('[itinerary.pdf](attachments/itinerary.pdf)');

  // Edit alt text on the Korean image and append a bare-filename reference to photo.png.
  const edited = [
    initial.replace(
      '![](<attachments/오사카 첫날.png>)',
      '![도톤보리 야경](<attachments/오사카 첫날.png>)',
    ),
    '![짧은 입력](photo.png)',
  ].join('\n\n');
  await area.fill(edited);

  // Switch back to rich editor and verify all images and the PDF block render intact.
  await pageBodyEl.getByTestId('body-mode-rich').click();
  await expect(area).toHaveCount(0);

  const images = pageBodyEl.locator('img[data-file-id]');
  await expect(images).toHaveCount(3);
  await expect(images.nth(1)).toHaveAttribute('alt', '도톤보리 야경');
  await expect(images.nth(2)).toHaveAttribute('alt', '짧은 입력');
  const firstId = await images.nth(0).getAttribute('data-file-id');
  expect(firstId).toBeTruthy();
  await expect(images.nth(2)).toHaveAttribute('data-file-id', firstId ?? '');
  await expect(pageBodyEl.locator('[data-file-block]')).toHaveCount(1);
  await expect(pageBodyEl.locator('[data-file-block] .doc-file-name')).toHaveText('itinerary.pdf');
});
