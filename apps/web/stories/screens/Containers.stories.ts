/**
 * Full-screen assembled Storybook stories for FVOCI workspace & personal
 * containers: Wiki (`WikiReading`, `WikiMobileTreeDrawer`), `Course`,
 * `Journal`, Personal `ThreeYearDiary`, and offline `Trip`.
 */
import type { Meta, StoryObj } from '@storybook/svelte';
import { expect, waitFor } from 'storybook/test';

import {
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

async function openWikiMobileTree(root: HTMLElement): Promise<void> {
  const screen = await waitForTestId(root, 'wiki-screen');
  if (screen.dataset.narrow === undefined) return;
  const button = await waitForTestId(root, 'open-page-tree');
  button.click();
  await waitForTestId(root, 'page-tree-scrim');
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
 * stops, budget expenses, packing notes, and offline SVG route map (zero tiles).
 */
export const Trip: Story = {
  args: {
    route: {
      kind: 'trip',
      workspaceId: STORY_TEAM_WS_ID,
      tripId: STORY_TRIP_ID,
      tripNote: STORY_TRIP_NOTE_IDS.day1,
    },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'trip-screen');
    await waitForTestId(canvasElement, 'trip-stage');
    await waitForTestId(canvasElement, 'trip-map-pane');
    await waitForTestId(canvasElement, 'trip-map');
    await waitForSelector(canvasElement, '.ProseMirror');
    await expect(canvasElement.querySelector('[data-testid="trip-workbook-bar"]')).toBeNull();
    await expect(canvasElement.querySelector('[data-testid="trip-skeleton"]')).toBeNull();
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
