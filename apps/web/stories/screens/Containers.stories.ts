/**
 * Full-screen assembled Storybook stories for FVOCI workspace & personal
 * containers: Wiki (`WikiReading`, `WikiMobileTreeDrawer`, `WikiSlideShow`),
 * `Course`, `Journal`, Personal `ThreeYearDiary`, and offline `Trip` with its
 * money and its passport.
 */
import type { Meta, StoryObj } from '@storybook/svelte';
import { expect, waitFor } from 'storybook/test';

import { clickTrigger, refuseFullScreen, storyLocale } from './actions.ts';
import {
  bi,
  STORY_COURSE_ID,
  STORY_COURSE_NODE_IDS,
  STORY_DIARY_ID,
  STORY_JOURNAL_ENTRY_IDS,
  STORY_JOURNAL_ID,
  STORY_PERSONAL_WS_ID,
  STORY_TEAM_WS_ID,
  STORY_TRIP_EMPTY_ID,
  STORY_TRIP_ID,
  STORY_TRIP_NOTE_IDS,
  STORY_WIKI_ID,
  STORY_WIKI_PAGE_IDS,
} from './ids.ts';
import ScreenShell from './ScreenShell.svelte';
import { SCREEN_TIMEOUT, waitForScreenReady, waitForSelector, waitForTestId } from './wait.ts';

async function openWikiMobileTree(root: HTMLElement, signal: AbortSignal): Promise<void> {
  const screen = await waitForTestId(root, 'wiki-screen', signal);
  if (screen.dataset.narrow === undefined) return;
  const button = await waitForTestId(root, 'open-page-tree', signal);
  button.click();
  await waitForTestId(root, 'page-tree-scrim', signal);
}

/** How many days the seeded trip has, each with a note of its own. */
const TRIP_DAYS = 3;

const TRIP_ROUTE = {
  kind: 'trip',
  workspaceId: STORY_TEAM_WS_ID,
  tripId: STORY_TRIP_ID,
  tripNote: STORY_TRIP_NOTE_IDS.day1,
} as const;

/** The page of a passport, once its frame has drawn it. */
async function passportPage(signal?: AbortSignal): Promise<HTMLElement> {
  const frame = await waitForSelector<HTMLIFrameElement>(
    document,
    '[data-testid="trip-passport-preview"]',
    signal,
  );
  return waitFor(
    () => {
      const page = frame.contentDocument?.body;
      if (!page?.querySelector('table')) throw new Error('The passport is not drawn yet');
      return page;
    },
    { timeout: SCREEN_TIMEOUT },
  );
}

const meta = {
  title: 'Screens/03 Wiki, Course, Journal, Diary & Trip',
  component: ScreenShell,
  tags: ['screen'],
  parameters: { layout: 'fullscreen', controls: { disable: true } },
} satisfies Meta<typeof ScreenShell>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Wiki reading screen with 3-level page tree, callout/code body, backlinks, and right-side TOC. */
export const WikiReading: Story = {
  args: {
    route: {
      kind: 'wiki',
      workspaceId: STORY_TEAM_WS_ID,
      wikiId: STORY_WIKI_ID,
      pageId: STORY_WIKI_PAGE_IDS.overview,
    },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'wiki-screen');
    await waitForTestId(canvasElement, 'page-tree-panel');
    await waitForSelector(canvasElement, '.ProseMirror h2');
  },
};

/**
 * Wiki with the mobile page-tree drawer open on narrow panes (`< 544px` pane width,
 * matching `@columns/pane`), and the persistent page tree sidebar visible on wider panes.
 */
export const WikiMobileTreeDrawer: Story = {
  args: {
    route: {
      kind: 'wiki',
      workspaceId: STORY_TEAM_WS_ID,
      wikiId: STORY_WIKI_ID,
      pageId: STORY_WIKI_PAGE_IDS.overview,
    },
    workspaceId: STORY_TEAM_WS_ID,
    onReady: openWikiMobileTree,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const screen = await waitForTestId(canvasElement, 'wiki-screen');
    const panel = await waitForTestId(canvasElement, 'page-tree-panel');
    if (screen.dataset.narrow !== undefined) {
      const scrim = await waitForTestId(canvasElement, 'page-tree-scrim');
      await waitFor(() => expect(scrim).toBeVisible(), { timeout: SCREEN_TIMEOUT });
      await waitFor(() => expect(panel).toBeVisible(), { timeout: SCREEN_TIMEOUT });
      await expect(panel).toHaveAttribute('role', 'dialog');
    } else {
      await waitFor(() => expect(panel).toBeVisible(), { timeout: SCREEN_TIMEOUT });
    }
  },
};

/**
 * The overview page presented as a talk, on the slide of its formula with the speaker's
 * notes beside it: the page is parted at its dividers, its code and callout on slides of
 * their own.
 */
export const WikiSlideShow: Story = {
  args: {
    route: {
      kind: 'wiki',
      workspaceId: STORY_TEAM_WS_ID,
      wikiId: STORY_WIKI_ID,
      pageId: STORY_WIKI_PAGE_IDS.overview,
    },
    workspaceId: STORY_TEAM_WS_ID,
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="page-present"]', signal);
      await waitForSelector(document, '[data-testid="wiki-slide"]', signal);
      for (let slide = 1; slide < 4; slide += 1) {
        await clickTrigger(document, '[data-testid="wiki-slides-next"]:enabled', signal);
      }
      await clickTrigger(document, '[data-testid="wiki-slides-notes-toggle"]', signal);
    },
  },
  beforeEach: refuseFullScreen,
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const show = await waitForTestId(document, 'wiki-slides');
    await expect((await waitForTestId(show, 'wiki-slides-count')).textContent).toMatch(/4.*5/);
    const slide = await waitForTestId(show, 'wiki-slide');
    await waitForSelector(slide, 'h2');
    await waitForSelector(slide, '.katex, math');
    // Its own words: the panel has a heading, and says so when a slide has no note.
    await expect(await waitForTestId(show, 'wiki-slides-notes')).toHaveTextContent(
      bi(
        storyLocale(),
        'ask the room for a query their last tool could not answer.',
        '예전 도구로 찾지 못했던 검색어를 청중에게 물어본다.',
      ),
    );
  },
};

/** Study course screen with chapter/unit outline, progress bar, schedule, and active unit body. */
export const Course: Story = {
  args: {
    route: {
      kind: 'course',
      workspaceId: STORY_TEAM_WS_ID,
      courseId: STORY_COURSE_ID,
      unitId: STORY_COURSE_NODE_IDS.unitTokio,
    },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'course-screen');
    await waitForTestId(canvasElement, 'unit-tree-panel');
    await waitForSelector(canvasElement, '.ProseMirror h2');
  },
};

/** Chronological journal with multi-day tagged timeline rail and rich open entry body. */
export const Journal: Story = {
  args: {
    route: {
      kind: 'journal',
      workspaceId: STORY_TEAM_WS_ID,
      journalId: STORY_JOURNAL_ID,
      entryId: STORY_JOURNAL_ENTRY_IDS.today,
    },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'journal-page');
    await waitForTestId(canvasElement, 'journal-screen');
    await waitForSelector(canvasElement, '.ProseMirror h2');
  },
};

/**
 * Private 3-Year Reflection Diary inside Personal Space (`ws-personal`), showing
 * 100% synthetic entries for November 13 across 2026, 2025, and 2024.
 */
export const ThreeYearDiary: Story = {
  args: {
    route: {
      kind: 'diary',
      workspaceId: STORY_PERSONAL_WS_ID,
      diaryId: STORY_DIARY_ID,
      monthDay: '11-13',
    },
    workspaceId: STORY_PERSONAL_WS_ID,
    diaryWrittenToday: true,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const diary = await waitForTestId(canvasElement, 'diary-page');
    await expect(diary).toHaveAttribute('data-month-day', '11-13');
    await waitForSelector(canvasElement, '[data-testid="diary-year"][data-date="2026-11-13"]');
    await waitForSelector(canvasElement, '[data-testid="diary-year"][data-date="2025-11-13"]');
    await waitForSelector(canvasElement, '[data-testid="diary-year"][data-date="2024-11-13"]');
    await expect(canvasElement.querySelector('[data-testid="diary-skeleton"]')).toBeNull();
  },
};

/**
 * Offline Jeju workshop Trip screen with multi-day itinerary, timed coordinate
 * stops as a timeline linked to its map, budget expenses, packing notes, and
 * offline SVG route map (zero tiles). All days are shown, and the stop chosen on
 * the timeline is chosen on the map; where one pane is shown at a time, it is theirs.
 */
export const Trip: Story = {
  args: {
    route: { ...TRIP_ROUTE, tripTab: 'map' },
    workspaceId: STORY_TEAM_WS_ID,
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="trip-map-whole"]', signal);
      await waitForSelector(root, '[data-testid="trip-timeline-day"]:nth-of-type(3)', signal);
      await clickTrigger(root, '[data-testid="trip-timeline-stop"]', signal);
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'trip-screen');
    await waitForTestId(canvasElement, 'trip-stage');
    await waitForTestId(canvasElement, 'trip-map-pane');
    const map = await waitForTestId(canvasElement, 'trip-map');
    await expect(map).toBeVisible();
    await waitForSelector(canvasElement, '.ProseMirror');
    const timeline = await waitForTestId(canvasElement, 'trip-timeline');
    await expect(timeline).toBeVisible();
    await expect(timeline.querySelectorAll('[data-testid="trip-timeline-day"]').length).toBe(
      TRIP_DAYS,
    );
    await waitForTestId(timeline, 'trip-timeline-leg');
    await waitForTestId(timeline, 'trip-timeline-where');
    const stop = await waitForSelector(timeline, '[data-stop][data-chosen]');
    const pins = map.querySelectorAll<SVGElement>('[data-testid="trip-map-pin"][data-selected]');
    await expect([...pins].map((pin) => pin.dataset.pin)).toEqual([stop.dataset.stop]);
    await expect(canvasElement.querySelector('[data-testid="trip-workbook-bar"]')).toBeNull();
    await expect(canvasElement.querySelector('[data-testid="trip-skeleton"]')).toBeNull();
  },
};

/** The money of the trip: its budget and what is left, what each day cost, and what for. */
export const TripExpensesBudget: Story = {
  args: {
    route: TRIP_ROUTE,
    workspaceId: STORY_TEAM_WS_ID,
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="trip-tab-money"]', signal);
      const meter = await waitForSelector(root, '[data-testid="trip-budget-meter"]', signal);
      meter.scrollIntoView({ block: 'center' });
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const money = await waitForTestId(canvasElement, 'trip-money-pane');
    const meter = await waitForTestId(money, 'trip-budget-meter');
    await expect(meter).toHaveAttribute('aria-valuemax', '1800000');
    await expect(Number(meter.getAttribute('aria-valuenow'))).toBeGreaterThan(1_000_000);
    await expect(money.querySelectorAll('[data-testid="trip-pace-day"]').length).toBe(TRIP_DAYS);
    await expect(
      money.querySelectorAll('[data-testid="trip-category-share"]').length,
    ).toBeGreaterThan(5);
    await waitForTestId(money, 'trip-expense');
  },
};

/**
 * The passport of the trip, to print or to keep on a phone: its days, where to stay, who
 * travels, and what each owes, with the budget and the private notes told.
 */
export const TripPassport: Story = {
  args: {
    route: TRIP_ROUTE,
    workspaceId: STORY_TEAM_WS_ID,
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="trip-passport-open"]', signal);
      for (const part of ['money', 'notes']) {
        const told = await waitForSelector(
          document,
          `[data-testid="trip-passport-with-${part}"]`,
          signal,
        );
        if (told.getAttribute('aria-checked') !== 'true') told.click();
      }
      await passportPage(signal);
    },
  },
  play: async ({ canvasElement, abortSignal }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'trip-passport');
    const locale = storyLocale();
    const told =
      locale === 'ko'
        ? ['제주 팀 워크숍', '서귀포 게스트하우스', '비자림 숲길', '이민준', '1,800,000']
        : ['Jeju Team Workshop', 'Seogwipo Guesthouse', 'Bijarim', 'Minjun Lee', '1,800,000'];
    // Of the overview note alone: neither the days nor the money tell it.
    const packing = bi(
      locale,
      'Pack USB-C adapters & windbreakers',
      'USB-C 어댑터와 바람막이 챙기기',
    );
    const tells = (withNotes: boolean): Promise<void> =>
      waitFor(
        async () => {
          const page = await passportPage(abortSignal);
          for (const words of told) await expect(page.textContent).toContain(words);
          await expect(page.textContent.includes(packing)).toBe(withNotes);
          await expect(page.ownerDocument.scripts.length).toBe(0);
        },
        { timeout: SCREEN_TIMEOUT },
      );
    await tells(true);
    const notes = '[data-testid="trip-passport-with-notes"]';
    await clickTrigger(document, notes, abortSignal);
    await tells(false);
    await clickTrigger(document, notes, abortSignal);
    await tells(true);
  },
};

/**
 * Newly created empty Trip screen showing the starter notes and the dismissible
 * `.xlsx` workbook quick-start bar inside the trip header.
 */
export const TripEmpty: Story = {
  args: {
    route: {
      kind: 'trip',
      workspaceId: STORY_TEAM_WS_ID,
      tripId: STORY_TRIP_EMPTY_ID,
    },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'trip-screen');
    await waitForTestId(canvasElement, 'trip-stage');
    await waitForTestId(canvasElement, 'trip-workbook-bar');
    await waitForTestId(canvasElement, 'trip-template-xlsx');
    await waitForTestId(canvasElement, 'trip-import-xlsx');
    await waitForTestId(canvasElement, 'trip-workbook-bar-dismiss');
    await waitForSelector(canvasElement, '.ProseMirror');
    await expect(canvasElement.querySelector('[data-testid="trip-skeleton"]')).toBeNull();
  },
};
