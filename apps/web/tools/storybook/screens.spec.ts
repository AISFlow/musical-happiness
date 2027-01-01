import { readFileSync } from 'node:fs';

import { expect, test, type Page } from '@playwright/test';

import { topBarFaults } from '../../e2e/top-bar.support.ts';
import { STORY_VIEWPORTS, type StoryViewport } from '../../stories/screens/viewports.ts';

import { assertNoBrowserErrors, browserErrors } from './browser-errors.ts';
import { attachNetworkWatchers } from './network.ts';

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
  'screens-07-',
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

/**
 * What a story opens its screen for, by the end of its id: seen at every viewport, or scrolled
 * to there, and not only on the page, as a pane the app hides on a narrow screen still is.
 */
const SEEN_EVERYWHERE: Readonly<Record<string, readonly string[]>> = {
  '--offline-cached-notice': ['offline-cached-notice', 'offline-refused'],
  '--canvas-presentation': ['canvas-presentation', 'canvas-slide'],
  '--wiki-slide-show': ['wiki-slide', 'wiki-slides-notes'],
  '--trip': ['trip-map', 'trip-timeline'],
  '--trip-expenses-budget': ['trip-budget-meter', 'trip-category-breakdown'],
  '--trip-passport': ['trip-passport-preview'],
  '--paper-compare-matrix': ['library-compare-matrix'],
  '--command-palette-actions': ['command-create'],
  '--academic-rnr-studio': ['rnr-progress', 'rnr-matrix'],
  '--ai-copilot-briefing': ['ai-qa-answer', 'workspace-ai-sources'],
  '--ai-copilot-save-briefing': ['ai-page-form', 'ai-page-preview'],
  '--course-schedule-planner': ['course-schedule-tab', 'plan-runtime', 'lecture-speed'],
  '--course-schedule-redistribute': ['schedule-pacing-card', 'redistribute-preview-mine'],
  '--course-bulk-lecture-dialog': ['bulk-totals', 'bulk-preview'],
  '--my-work-triage': ['my-work-horizon', 'my-work-batch-count'],
  '--catalog-recap': ['catalog-recap-total', 'catalog-recap-export'],
  '--board-automations-dry-run': ['automation-dry-run-said'],
  '--migration-readiness': ['migration-scorecard', 'migration-score-status'],
  '--journal-filter-matrix': ['journal-tag-filters', 'journal-timeline-seal-count'],
  '--journal-templates': ['journal-template-dialog'],
  '--today-learning': ['learning-pace-amounts', 'learning-item-position'],
  '--today-reviews': ['fsrs-forecast-recall', 'fsrs-forecast-detail'],
  '--gantt': ['gantt-plan'],
  '--reader': ['reader-highlights', 'reader-send-open'],
  '--goals': ['goal-forecast', 'goal-linked'],
  '--board-insights': ['insights-bottleneck', 'insights-aging-groups'],
  '--board-automations': ['automation-notices'],
  '--document-studio': ['studio-stats-pages', 'studio-goal-bar'],
  '--intake-form': ['intake-progress'],
  '--booking-page': ['booking-zones', 'booking-slot-host'],
  '--public-site': ['site-reading'],
};
/**
 * What the browser keeps for a story, or its opener brings it to, by the end of its id: there
 * again once the toolbar switches the language, which draws the screen anew and plays nothing.
 */
const KEPT_IN_EACH_LANGUAGE: Readonly<Record<string, string>> = {
  '--today-all': '[data-testid="plan-block"]',
  '--today-learning': '[data-testid="learning-pace-amounts"]:has-text("1.4x")',
  '--gantt': '[data-baseline]',
  '--document-studio': '[data-testid="studio-goal-progress"]',
  '--booking-page': '[data-testid="booking-slot-host"]',
  '--course-schedule-planner': '[data-testid="plan-runtime"]:has-text("1.4x")',
  '--intake-form': '[data-testid="intake-progress"][aria-valuenow="2"]',
};
/**
 * What a story takes away with the language it was drawn in, by the end of its id: not there in
 * the next. The draft of the form is, which would be given back in the words of the first, and
 * said to be back.
 */
const GONE_WITH_THE_LANGUAGE: Readonly<Record<string, string>> = {
  '--intake-form': '[data-testid="intake-draft-clear"]',
};
/**
 * Chromium's word on the script Playwright puts in every new document for its trace, where the
 * document runs none: the page of a trip's passport, drawn anew as the story turns the private
 * notes off and on. Without a trace nothing is said, and the story asserts that the page itself
 * brings no script.
 */
const TRACE_KEPT_OUT: Readonly<Record<string, readonly string[]>> = {
  '--trip-passport': [
    "Blocked script execution in 'about:srcdoc' because the document's frame is sandboxed and the 'allow-scripts' permission is not set.",
  ],
};
for (const ending of [
  SEEN_EVERYWHERE,
  KEPT_IN_EACH_LANGUAGE,
  GONE_WITH_THE_LANGUAGE,
  TRACE_KEPT_OUT,
].flatMap(Object.keys)) {
  if (!screenStories.some((story) => story.id.endsWith(ending))) {
    throw new Error(`No screen story ends in ${ending}`);
  }
}

function expectedStageOf(viewport: StoryViewport): 'compact' | 'medium' | 'expanded' {
  return viewport.tier === 'wide' ? 'expanded' : viewport.tier;
}

/**
 * Whether a reader gets to `part`, run in the page: nothing cuts it off, or what it is in can be
 * scrolled and has room to show it, and is itself not cut off. `toBeVisible` holds as well for
 * what lies past the edge of a frame that only clips, or in a list squeezed to nothing.
 */
function isReachable(part: Element): boolean {
  /** As much as a reader has to see at a time of what is brought by in pieces, in pixels. */
  const ENOUGH = 48;
  const whole = part.getBoundingClientRect();
  // What has to show, from where to where, and how high: all of the part, until a scroller holds it.
  let [top, bottom, needed] = [whole.top, whole.bottom, whole.height];
  /** Cuts what shows to what lies from `from` to `to`; whether what is needed is left. */
  const showsWithin = (from: number, to: number): boolean => {
    [top, bottom] = [Math.max(top, from - 1), Math.min(bottom, to + 1)];
    return bottom - top >= needed;
  };
  const page = document.documentElement;
  let at = part;
  // What is fixed is cut off by the window, and not by what it stands in.
  while (getComputedStyle(at).position !== 'fixed') {
    const box = at.parentElement;
    if (!box) {
      return page.scrollHeight > page.clientHeight
        ? page.clientHeight >= Math.min(needed, ENOUGH)
        : showsWithin(0, page.clientHeight);
    }
    const style = getComputedStyle(box);
    const edge = box.getBoundingClientRect();
    if (/auto|scroll/.test(style.overflowY) && box.scrollHeight > box.clientHeight) {
      // It brings by what it holds in the room its padding leaves: a scroller with no height
      // brings nothing to see. From here on what has to show is where in it the part can be
      // brought, as far as it scrolls: its last row never comes to its top.
      const room =
        box.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom);
      needed = Math.min(needed, ENOUGH);
      if (room < needed) return false;
      const [up, down] = [box.scrollHeight - box.clientHeight - box.scrollTop, box.scrollTop];
      [top, bottom] = [Math.max(edge.top, top - up), Math.min(edge.bottom, bottom + down)];
      // How far it scrolls is told in whole pixels and a box falls on parts of one: a way short
      // by less than a pixel is short by that rounding, and all of it is what has to show. Boxes
      // on whole pixels get nothing by this: a frame's pixel to spare stays their only one.
      const way = bottom - top;
      if (way > 0 && needed - way < 1) needed = Math.min(needed, way);
    } else if (style.overflowY !== 'visible' && !showsWithin(edge.top, edge.bottom)) {
      return false;
    }
    at = box;
  }
  return showsWithin(0, page.clientHeight);
}

/** How long no request may begin or end before the network has settled, as long as `networkidle` asks. */
const QUIET_MS = 500;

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

test('the reach check tells a part a reader gets to from one that is cut off', async ({ page }) => {
  const part = '<p id="part" style="height: 20px; margin: 0">part</p>';
  const tall = '<div style="height: 2000px"></div>';
  const frame = (inside: string, height = 100): string =>
    `<div style="height: ${height}px; overflow: hidden">${inside}</div>`;
  const scroller = (inside: string, style = 'height: 200px'): string =>
    `<div style="${style}; overflow: auto">${inside}</div>`;
  const layouts: readonly [what: string, markup: string, reached: boolean][] = [
    ['on a page with nothing over it', part, true],
    ['far down a page that scrolls', tall + part, true],
    ['past the edge of a frame that only clips', frame(tall + part), false],
    ['far down a list that scrolls', scroller(tall + part), true],
    [
      'in a list squeezed to its padding',
      scroller(tall + part, 'height: 0; padding: 8px 0'),
      false,
    ],
    ['in a list past the edge of a frame', frame(tall + scroller(tall + part)), false],
    ['in the middle of a list a frame cuts short', frame(scroller(tall + part + tall)), true],
    ['last in a list a frame cuts short', frame(scroller(tall + part)), false],
    ['last in a list, part of a pixel high', scroller(tall + part.replace('20px', '20.4px')), true],
    ['last in a list a frame cuts by two pixels', frame(scroller(tall + part), 198), false],
    ['first in a list a frame cuts short', frame(scroller(part + tall)), true],
    ['in a list far down a pane that scrolls', scroller(tall + scroller(tall + part)), true],
    [
      'fixed below the window',
      part.replace('height', 'position: fixed; top: 5000px; height'),
      false,
    ],
    [
      'fixed in the window, in a frame it is not in',
      frame(tall + part.replace('height', 'position: fixed; top: 0; height')),
      true,
    ],
  ];
  for (const [what, markup, reached] of layouts) {
    await page.setContent(`<!doctype html><body style="margin: 0">${markup}</body>`);
    expect(await page.locator('#part').evaluate(isReachable), what).toBe(reached);
  }
});

for (const story of overviewStories) {
  test(`overview: ${story.id}`, async ({ page }, info) => {
    const errors = browserErrors(page);
    const { failedRequests, badResponses, settled } = attachNetworkWatchers(page, QUIET_MS);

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
    await settled();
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
    const ending = story.id.slice(story.id.indexOf('--'));
    const errors = browserErrors(page, TRACE_KEPT_OUT[ending]);
    const { failedRequests, badResponses, settled } = attachNetworkWatchers(page, QUIET_MS);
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
    await settled();

    const seen = SEEN_EVERYWHERE[ending] ?? [];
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
      for (const testId of seen) {
        const part = page.getByTestId(testId);
        const where = `${story.id} @ ${vp.id}: ${testId}`;
        await expect(part, where).toBeVisible();
        await expect
          .poll(() => part.evaluate(isReachable), { message: `${where} can be reached` })
          .toBe(true);
      }
      if ((await page.getByTestId('top-bar').count()) > 0) {
        await expect
          .poll(() => topBarFaults(page), { message: `${story.id} @ ${vp.id}: the top bar` })
          .toEqual([]);
        // The frame of the app only clips: a story that scrolls it takes the bar off the screen.
        const box = await page.getByTestId('top-bar').first().boundingBox();
        expect(
          box?.y,
          `${story.id} @ ${vp.id}: the top bar is on the screen`,
        ).toBeGreaterThanOrEqual(0);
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

for (const [ending, kept] of Object.entries(KEPT_IN_EACH_LANGUAGE)) {
  test(`language switched: ${ending}`, async ({ page }, info) => {
    const id = screenStories.find((story) => story.id.endsWith(ending))?.id ?? '';
    const errors = browserErrors(page);
    const [first, second] = info.project.name === 'ko-dark-390' ? ['ko', 'en'] : ['en', 'ko'];
    await page.goto(`iframe.html?id=${id}&viewMode=story&globals=locale:${first}`);
    await expect(page.locator('html')).toHaveAttribute('data-story-result', 'success', {
      timeout: 15_000,
    });
    await expect(page.locator(kept).first()).toBeVisible();

    // What the toolbar tells the preview; the screen drawn before it is marked, to tell the new one.
    await page.evaluate((locale) => {
      document.querySelector('[data-screen-ready]')?.setAttribute('data-before', '');
      const { __STORYBOOK_ADDONS_CHANNEL__: channel } = globalThis as unknown as {
        __STORYBOOK_ADDONS_CHANNEL__: { emit: (event: string, told: object) => void };
      };
      channel.emit('updateGlobals', { globals: { locale } });
    }, second);
    await expect(page.locator('[data-screen-ready="true"]:not([data-before])')).toBeVisible({
      timeout: 15_000,
    });
    await expect(page.locator('html')).toHaveAttribute('lang', second);
    await expect(page.locator(kept).first()).toBeVisible();
    const gone = GONE_WITH_THE_LANGUAGE[ending];
    if (gone) {
      // Said a frame after the screen is drawn, where it is said at all.
      await settleFrame(page);
      await expect(page.locator(gone)).toHaveCount(0);
    }
    await assertNoBrowserErrors(errors, id);
  });
}
