import { readFileSync } from 'node:fs';

import { expect, test, type Page, type Request } from '@playwright/test';

import { topBarFaults } from '../../e2e/top-bar.support.ts';
import { STORY_VIEWPORTS, type StoryViewport } from '../../stories/screens/viewports.ts';

import { assertNoBrowserErrors, browserErrors } from './browser-errors.ts';

interface Entry {
  id: string;
  type: string;
  tags?: readonly string[];
}

const REQUIRED_GROUPS = [
  'screens-01-',
  'screens-02-',
  'screens-03-',
  'screens-04-',
  'screens-05-',
  'screens-06-',
] as const;

const index = JSON.parse(
  readFileSync(new URL('../../storybook-static/index.json', import.meta.url), 'utf8'),
) as { entries: Record<string, Entry> };
const entries = Object.values(index.entries).filter((entry) => entry.type === 'story');
const screenStories = entries.filter((entry) => entry.tags?.includes('screen') === true);
const overviewStories = entries.filter((entry) => entry.tags?.includes('overview') === true);

if (screenStories.length === 0) throw new Error('The built Storybook contains no screen stories');
if (overviewStories.length === 0) {
  throw new Error('The built Storybook contains no overview stories');
}
for (const prefix of REQUIRED_GROUPS) {
  if (!screenStories.some((story) => story.id.startsWith(prefix))) {
    throw new Error(`Missing screen stories for required group ${prefix}`);
  }
}

function expectedStageOf(viewport: StoryViewport): 'compact' | 'medium' | 'expanded' {
  return viewport.tier === 'wide' ? 'expanded' : viewport.tier;
}

function attachNetworkWatchers(page: Page): {
  readonly failedRequests: string[];
  readonly badResponses: string[];
} {
  const failedRequests: string[] = [];
  const badResponses: string[] = [];
  page.on('requestfailed', (request) => {
    failedRequests.push(`${request.url()} (${request.failure()?.errorText ?? 'failed'})`);
  });
  page.on('response', (response) => {
    if (response.status() >= 400) badResponses.push(`${response.status()} ${response.url()}`);
  });
  return { failedRequests, badResponses };
}

async function settleFrame(page: Page): Promise<void> {
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise<void>((resolve) =>
      requestAnimationFrame(() => {
        requestAnimationFrame(() => {
          resolve();
        });
      }),
    );
  });
}

for (const story of overviewStories) {
  test(`overview: ${story.id}`, async ({ page }, info) => {
    const errors = browserErrors(page);
    const { failedRequests, badResponses } = attachNetworkWatchers(page);
    const inflight = new Set<Request>();
    page.on('request', (request) => {
      inflight.add(request);
    });
    page.on('requestfinished', (request) => {
      inflight.delete(request);
    });
    page.on('requestfailed', (request) => {
      inflight.delete(request);
    });

    const korean = info.project.name === 'ko-dark-390';
    const globals = korean
      ? 'locale:ko;theme:dark;density:comfortable'
      : 'locale:en;theme:light;density:compact';
    await page.goto(`iframe.html?id=${story.id}&viewMode=story&globals=${globals}`);
    await expect(page.locator('html')).toHaveAttribute('data-story-finished', story.id, {
      timeout: 20_000,
    });
    await expect(page.locator('html')).toHaveAttribute('data-story-result', 'success');
    await expect(page.locator('body')).not.toHaveClass(/sb-show-errordisplay/);
    await expect(page.locator('iframe[data-overview-viewport]')).toHaveCount(
      STORY_VIEWPORTS.length,
    );
    await expect.poll(() => inflight.size).toBe(0);
    for (const frame of page.frames()) {
      await frame.evaluate(() => document.fonts.ready);
    }
    expect(failedRequests, `${story.id}: failed requests`).toEqual([]);
    expect(badResponses, `${story.id}: HTTP >= 400`).toEqual([]);
    await assertNoBrowserErrors(errors, story.id);
  });
}

for (const story of screenStories) {
  test(`6-viewports: ${story.id}`, async ({ page }, info) => {
    const errors = browserErrors(page);
    const { failedRequests, badResponses } = attachNetworkWatchers(page);
    const korean = info.project.name === 'ko-dark-390';
    const globals = korean
      ? 'locale:ko;theme:dark;density:comfortable'
      : 'locale:en;theme:light;density:compact';

    await page.goto(`iframe.html?id=${story.id}&viewMode=story&globals=${globals}`);
    await expect(page.locator('html')).toHaveAttribute('data-story-finished', story.id, {
      timeout: 15_000,
    });
    await expect(page.locator('html')).toHaveAttribute('data-story-result', 'success');
    await expect(page.locator('html')).toHaveAttribute('lang', korean ? 'ko' : 'en');
    await expect(page.locator('html')).toHaveClass(korean ? /dark/ : /^(?!.*\bdark\b)/);
    await expect(page.locator('html')).toHaveAttribute(
      'data-density',
      korean ? 'comfortable' : 'compact',
    );
    await page.waitForLoadState('networkidle');

    for (const vp of STORY_VIEWPORTS) {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await settleFrame(page);

      await expect(page.locator('html'), `${story.id} @ ${vp.id}`).toHaveAttribute(
        'data-story-result',
        'success',
      );
      await expect(page.locator('#storybook-root'), `${story.id} @ ${vp.id}`).not.toBeEmpty();
      await expect(page.locator('body'), `${story.id} @ ${vp.id}`).not.toHaveClass(
        /sb-show-errordisplay/,
      );

      const shell = page.getByTestId('app-shell');
      if ((await shell.count()) > 0) {
        await expect(shell, `${story.id} @ ${vp.id}: app-shell data-stage`).toHaveAttribute(
          'data-stage',
          expectedStageOf(vp),
        );
      }
      if ((await page.getByTestId('top-bar').count()) > 0) {
        await expect
          .poll(() => topBarFaults(page), { message: `${story.id} @ ${vp.id}: the top bar` })
          .toEqual([]);
      }

      await expect
        .poll(
          () =>
            page.evaluate(
              () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
            ),
          { message: `${story.id} @ ${vp.id}: horizontal overflow` },
        )
        .toBeLessThanOrEqual(0);
    }

    await expect(page.locator('.doc-diagram[data-state="pending"]')).toHaveCount(0);
    expect(failedRequests, `${story.id}: failed requests`).toEqual([]);
    expect(badResponses, `${story.id}: HTTP >= 400`).toEqual([]);
    await assertNoBrowserErrors(errors, story.id);
  });
}
