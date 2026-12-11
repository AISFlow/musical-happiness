/**
 * Wave 29L live PG18 + S3 end-to-end verification:
 * - `/2단` & `/3단` multi-column layout blocks (side-by-side on 1280/1920/2560, stacked on 390×844 with zero overflow)
 * - Page cover banner (gradient/uploaded, focal-point reposition `0..=100%`); a board's from its "…"
 * - SSRF-safe `/북마크` web preview cards with zero external image hotlinks
 */
import { expect, test } from '@playwright/test';

import { nameThePage, newWiki, pageBody } from '../e2e/wiki.support.ts';

import {
  boardPath,
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

const PNG_1X1 = Buffer.from([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
  0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
  0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
  0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
  0x42, 0x60, 0x82,
]);

test.use({ locale: 'en-US', viewport: { width: 1280, height: 800 } });

test('multi-column /2단·/3단 blocks, cover banner reposition, and /북마크 cards persist and adapt across 4 viewports', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('notion-layout');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, { title: '분기 대시보드' });

  const errors = watchErrors(page);
  await page.goto('/');
  await signInOnPage(page, owner);

  await newWiki(page, '연구실 핸드북');
  await page.getByTestId('wiki-first-page').click();
  await nameThePage(page, '아키텍처 개요');
  await expect(page.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');

  // 1. Cover banner: gradient preset -> uploaded raster cover -> vertical reposition (30%)
  await page.getByTestId('banner-add-cover').click();
  const cover = page.getByTestId('page-cover-banner');
  await expect(cover).toHaveAttribute('data-cover-kind', 'gradient');
  await page.getByTestId('banner-preset-indigo').click();
  await expect(cover).toHaveAttribute('data-cover-preset', 'indigo');

  await page.getByTestId('banner-file-input').setInputFiles({
    name: 'banner.png',
    mimeType: 'image/png',
    buffer: PNG_1X1,
  });
  const coverImg = page.getByTestId('page-cover-image');
  await expect(coverImg).toBeVisible();
  await page.getByTestId('banner-reposition').click();
  await page.getByTestId('banner-position-slider').fill('30');
  await page.getByTestId('banner-reposition-save').click();
  await expect(coverImg).toHaveCSS('object-position', '50% 30%');

  // 2. /2단 -> upgrade to 3 columns + /북마크 preview card
  const body = pageBody(page);
  await body.click();
  await page.keyboard.type('/2단');
  const slash = page.locator('[data-suggestions="slash"]');
  await expect(slash.getByRole('option').first()).toBeVisible();
  await page.keyboard.press('Enter');

  const colList = page.getByTestId('page-body').locator('[data-column-list]');
  await expect(colList).toHaveAttribute('data-columns', '2');
  await page.keyboard.type('첫 번째 단: 연구 목표와 핵심 가설을 정리합니다.');

  await colList.locator('[data-column-item]').nth(1).click();
  await page.keyboard.type('두 번째 단: 실험 일정과 검증 지표입니다.');

  await colList.getByTestId('column-add').click();
  await expect(colList).toHaveAttribute('data-columns', '3');
  await page.keyboard.type('세 번째 단: 참고 문헌 및 링크 모음.');
  await page.keyboard.press('Enter');
  await page.keyboard.type('/북마크');
  await expect(slash.getByRole('option').first()).toBeVisible();
  await page.keyboard.press('Enter');

  await page.getByTestId('bookmark-url-input').fill('https://127.0.0.1/blocked-ssrf-fallback');
  await page.getByTestId('bookmark-url-submit').click();

  const card = page.getByTestId('page-body').locator('[data-bookmark-card]');
  await expect(card).toBeVisible();
  await expect(card.locator('img')).toHaveCount(0);
  await expect(card.locator('a.doc-bookmark-card-link')).toHaveAttribute(
    'href',
    'https://127.0.0.1/blocked-ssrf-fallback',
  );

  // Reload to prove full Yjs + PG18 + S3 round-trip persistence
  await page.reload();
  await expect(page.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');
  await expect(page.getByTestId('page-cover-image')).toHaveCSS('object-position', '50% 30%');
  await expect(page.getByTestId('page-body').locator('[data-column-list]')).toHaveAttribute(
    'data-columns',
    '3',
  );
  await expect(page.getByTestId('page-body').locator('[data-bookmark-card]')).toBeVisible();

  // 3. Multi-viewport layout verification: side-by-side on 1280/1920/2560, stacked on 390×844
  for (const [width, height] of [
    [1280, 800],
    [1920, 1080],
    [2560, 1440],
  ] as const) {
    await page.setViewportSize({ width, height });
    const items = page.getByTestId('page-body').locator('[data-column-item]');
    await expect(items).toHaveCount(3);
    const b0 = await items.nth(0).boundingBox();
    const b1 = await items.nth(1).boundingBox();
    const b2 = await items.nth(2).boundingBox();
    if (!b0 || !b1 || !b2) throw new Error('missing column bounding boxes');
    expect(Math.abs(b0.y - b1.y)).toBeLessThan(6);
    expect(b1.x).toBeGreaterThan(b0.x + 40);
    expect(b2.x).toBeGreaterThan(b1.x + 40);
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth <= window.innerWidth,
    );
    expect(overflow).toBe(true);
  }

  await page.setViewportSize({ width: 390, height: 844 });
  const mobileItems = page.getByTestId('page-body').locator('[data-column-item]');
  // The three are read one after another, the first maybe before the narrow layout is
  // the one drawn: asked again until all three are read in it.
  await expect(async () => {
    const m0 = await mobileItems.nth(0).boundingBox();
    const m1 = await mobileItems.nth(1).boundingBox();
    const m2 = await mobileItems.nth(2).boundingBox();
    if (!m0 || !m1 || !m2) throw new Error('missing mobile column bounding boxes');
    expect(m1.y).toBeGreaterThanOrEqual(m0.y + m0.height - 4);
    expect(m2.y).toBeGreaterThanOrEqual(m1.y + m1.height - 4);
  }).toPass();
  const mobileFits = await page.evaluate(
    () => document.documentElement.scrollWidth <= window.innerWidth,
  );
  expect(mobileFits).toBe(true);

  // 4. A board draws no banner until it has a cover, which its "…" puts on and takes off
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(boardPath(board));
  await expect(page.getByTestId('board-page')).toBeVisible();
  await expect(page.getByTestId('page-banner-header')).toHaveCount(0);
  await page.getByTestId('view-header').locator('[data-tool="more"]').click();
  await page.getByRole('menuitem', { name: 'Add cover' }).click();
  await expect(page.getByTestId('page-cover-banner')).toBeVisible();
  await page.getByTestId('banner-remove-cover').click();
  await expect(page.getByTestId('page-cover-banner')).toHaveCount(0);

  expect(errors).toEqual([]);
  await api.dispose();
});
