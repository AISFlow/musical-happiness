import { readFileSync } from 'node:fs';

import { expect, test, type Request } from '@playwright/test';
import { assertNoBrowserErrors, browserErrors } from './browser-errors.ts';

interface Entry {
  id: string;
  type: string;
  tags?: readonly string[];
}

const index = JSON.parse(
  readFileSync(new URL('../../storybook-static/index.json', import.meta.url), 'utf8'),
) as { entries: Record<string, Entry> };
const stories = Object.values(index.entries).filter((entry) => entry.type === 'story');
if (stories.length === 0) throw new Error('The built Storybook contains no stories');

for (const story of stories) {
  test(story.id, async ({ page }, info) => {
    const errors = browserErrors(page);
    const isOverview = story.tags?.includes('overview') === true;
    const inflight = new Set<Request>();
    if (isOverview) {
      page.on('request', (request) => {
        inflight.add(request);
      });
      page.on('requestfinished', (request) => {
        inflight.delete(request);
      });
      page.on('requestfailed', (request) => {
        inflight.delete(request);
      });
    }
    const korean = info.project.name === 'ko-dark-390';
    const globals = korean ? 'locale:ko;theme:dark' : 'locale:en;theme:light';
    await page.goto(`iframe.html?id=${story.id}&viewMode=story&globals=${globals}`);
    await expect(page.locator('html')).toHaveAttribute(
      'data-story-finished',
      story.id,
      isOverview ? { timeout: 20_000 } : undefined,
    );
    await expect(page.locator('html')).toHaveAttribute('data-story-result', 'success');
    await expect(page.locator('html')).toHaveAttribute('lang', korean ? 'ko' : 'en');
    await expect(page.locator('html')).toHaveClass(korean ? /dark/ : /^(?!.*\bdark\b)/);
    await expect(page.locator('#storybook-root')).not.toBeEmpty();
    await expect(page.locator('body')).not.toHaveClass(/sb-show-errordisplay/);
    if (isOverview) {
      // Multi-iframe overview stories hit Playwright's cross-frame `_recalculateNetworkIdle`
      // deadlock when child iframes fetch lazy chunks asynchronously; wait for all active
      // requests and fonts across every frame directly instead.
      await expect.poll(() => inflight.size).toBe(0);
      for (const frame of page.frames()) {
        await frame.evaluate(() => document.fonts.ready);
      }
    } else {
      await page.waitForLoadState('networkidle');
      await page.evaluate(() => document.fonts.ready);
    }
    await expect(page.locator('.doc-diagram[data-state="pending"]')).toHaveCount(0);
    await assertNoBrowserErrors(errors, story.id);
  });
}

test('the guard rejects console errors and exceptions delayed beyond a second', async ({
  page,
}) => {
  const errors = browserErrors(page);
  await page.goto('about:blank');
  await page.setContent(`<main>Example settled page</main><script>
    setTimeout(() => {
      console.error('example delayed console failure');
      throw new Error('example delayed uncaught failure');
    }, 1500);
  </script>`);
  // No polling for the injected errors: the same guard used by every story must reject.
  await expect(assertNoBrowserErrors(errors, 'delayed example')).rejects.toThrow('browser errors');
  expect(errors).toEqual(['example delayed console failure', 'example delayed uncaught failure']);
});

test('the language toolbar refreshes a mounted story', async ({ page }) => {
  const errors = browserErrors(page);
  await page.goto(
    'iframe.html?id=activity-audit-list--every-action&viewMode=story&globals=locale:en;theme:light',
  );
  await expect(page.locator('html')).toHaveAttribute('data-story-result', 'success');
  const before = await page.getByTestId('audit-list').innerText();
  // The same public channel event the manager toolbar sends to the iframe.
  await page.evaluate(() => {
    const channel = (
      window as unknown as {
        __STORYBOOK_ADDONS_CHANNEL__: { emit: (event: string, payload: unknown) => void };
      }
    ).__STORYBOOK_ADDONS_CHANNEL__;
    channel.emit('updateGlobals', {
      globals: { locale: 'ko', theme: 'dark', density: 'comfortable', textSize: '150' },
    });
  });
  await expect(page.locator('html')).toHaveAttribute('lang', 'ko');
  await expect(page.locator('html')).toHaveClass(/dark/);
  await expect(page.locator('html')).toHaveAttribute('data-density', 'comfortable');
  await expect(page.locator('html')).toHaveCSS('font-size', '24px');
  await expect(page.getByTestId('audit-list')).not.toHaveText(before);
  await expect(page.getByTestId('audit-list')).toContainText('워크스페이스');
  expect(errors).toEqual([]);
});

test.describe('a reader in another time zone', () => {
  test.use({ timezoneId: 'America/Los_Angeles' });
  test('the audit example keeps its stated time zone', async ({ page }) => {
    await page.goto(
      'iframe.html?id=activity-audit-list--every-action&viewMode=story&globals=locale:en',
    );
    await expect(page.locator('html')).toHaveAttribute('data-story-result', 'success');
    await expect(page.locator('time').first()).toHaveText('Nov 13, 2026, 12:00 PM');
  });
});

for (const kind of ['mermaid', 'formula'] as const) {
  test(`${kind} keeps its source while the renderer loads`, async ({ page }) => {
    const errors = browserErrors(page);
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let intercepted = false;
    const library = kind === 'mermaid' ? /\/mermaid\.core-[^/]+\.js$/ : /\/katex-[^/]+\.js$/;
    await page.route(library, async (route) => {
      intercepted = true;
      await gate;
      await route.continue();
    });
    try {
      await page.goto(`iframe.html?id=editor-blocks-${kind}--loading-then-drawn&viewMode=story`, {
        waitUntil: 'domcontentloaded',
      });
      await expect.poll(() => intercepted).toBe(true);
      if (kind === 'mermaid') {
        await expect(page.locator('.doc-diagram[data-state="pending"]')).toHaveCount(1);
        await expect(page.locator('pre > code.language-mermaid')).toBeVisible();
      } else {
        await expect(page.locator('.doc-math')).toHaveText('E = mc^2');
        await expect(page.locator('.katex')).toHaveCount(0);
      }
    } finally {
      release();
    }
    await expect(page.locator('#storybook-root [data-state="drawn"]')).toHaveCount(1);
    await expect(page.locator('html')).toHaveAttribute('data-story-result', 'success');
    expect(errors).toEqual([]);
  });
}

test('formula controls return drawn math to its source and draw it again', async ({ page }) => {
  const errors = browserErrors(page);
  const storyId = 'editor-blocks-formula--drawn';
  await page.goto(`iframe.html?id=${storyId}&viewMode=story`);
  const formula = page.locator('.doc-math');
  await expect(formula).toHaveAttribute('data-state', 'drawn');
  for (const draw of [false, true]) {
    await page.evaluate(
      ({ storyId, draw }) => {
        const channel = (
          window as unknown as {
            __STORYBOOK_ADDONS_CHANNEL__: { emit: (event: string, payload: unknown) => void };
          }
        ).__STORYBOOK_ADDONS_CHANNEL__;
        channel.emit('updateStoryArgs', { storyId, updatedArgs: { draw } });
      },
      { storyId, draw },
    );
    if (draw) await expect(formula).toHaveAttribute('data-state', 'drawn');
    else {
      await expect(formula).toHaveText('E = mc^2');
      await expect(formula.locator('.katex')).toHaveCount(0);
    }
  }
  expect(errors).toEqual([]);
});
