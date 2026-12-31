/**
 * Full-screen assembled Storybook stories for the FVOCI Today Hub and AppShell
 * layout states (`All`, `Today's learning`, `Today's reviews`, collapsed
 * sidebar strip, and open mobile/tablet navigation drawer).
 */
import type { Meta, StoryObj } from '@storybook/svelte';
import { expect, waitFor } from 'storybook/test';

import { openForecast, readsPacedDay } from './flow-steps.ts';
import { STORY_TEAM_WS_ID } from './ids.ts';
import ScreenShell from './ScreenShell.svelte';
import { keepLecturePace } from './seed-csat-course.ts';
import { keepTodayPlan, STORY_PLAN } from './seed-today-plan.ts';
import { SCREEN_TIMEOUT, shows, waitForScreenReady, waitForTestId } from './wait.ts';

const meta = {
  title: 'Screens/01 Today & Shell',
  component: ScreenShell,
  tags: ['screen'],
  parameters: { layout: 'fullscreen', controls: { disable: true } },
} satisfies Meta<typeof ScreenShell>;

export default meta;
type Story = StoryObj<typeof meta>;

/**
 * Unified Today Hub (`/today`) showing the daily routines strip, due goal
 * check-in, unwritten 3-Year Diary prompt, due cards, due learning units, due
 * reviews, upcoming study meeting, and active Jeju workshop trip, under the
 * day planned in blocks of time and a focus timer paused in its third round.
 * Switches to two columns at the `1440×900` wide boundary and `1920×1080`.
 */
export const TodayAll: Story = {
  args: {
    route: { kind: 'todayHub' },
    diaryWrittenToday: false,
    keep: keepTodayPlan,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'today-hub-page');
    await waitForTestId(canvasElement, 'today-hub-tabs');
    await waitForTestId(canvasElement, 'today-hub-diaries');
    await waitForTestId(canvasElement, 'today-hub-diary-write');
    await waitForTestId(canvasElement, 'today-hub-cards');
    await waitForTestId(canvasElement, 'today-hub-units');
    await waitForTestId(canvasElement, 'today-hub-reviews');
    await waitForTestId(canvasElement, 'today-hub-meetings');
    await waitForTestId(canvasElement, 'today-hub-trips');
    await waitForTestId(canvasElement, 'today-goal-checkins');
    await waitForTestId(canvasElement, 'today-routines');
    const planner = await waitForTestId(canvasElement, 'day-planner');
    await waitFor(
      () =>
        expect(planner.querySelectorAll('[data-testid="plan-block"]').length).toBe(
          STORY_PLAN.length,
        ),
      { timeout: SCREEN_TIMEOUT },
    );
    await expect(await waitForTestId(canvasElement, 'focus-timer')).toHaveAttribute(
      'data-status',
      'paused',
    );
    await expect(await waitForTestId(canvasElement, 'focus-clock')).toHaveTextContent('15:00');
    await expect(canvasElement.querySelector('[data-testid="today-hub-skeleton"]')).toBeNull();
  },
};

/**
 * Today's Learning (`/w/ws-team/learning/today`) inside the full FVOCI shell,
 * populated with overdue and due-today course units from the Rust study track, played at 1.4x,
 * the overdue one from where it was left.
 */
export const TodayLearning: Story = {
  args: {
    route: { kind: 'learningToday', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
    keep: () => keepLecturePace('today', { speed: 1.4, bufferMin: 0 }),
  },
  play: readsPacedDay,
};

/**
 * Today's Reviews (`/w/ws-team/reviews/today`) inside the full FVOCI shell,
 * combining scheduled course unit reviews with due personal FSRS flashcards, and what the next
 * 30 days hold of the deck.
 */
export const TodayReviews: Story = {
  args: {
    route: { kind: 'reviewsToday', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
    onReady: openForecast,
  },
  play: async (played) => {
    await shows(
      [
        'today-hub-page',
        'today-reviews-screen',
        'today-reviews-list',
        'fsrs-deck-panel',
        'fsrs-card-list',
        'fsrs-forecast-recall',
        '[data-testid="fsrs-forecast-day"][data-day="30"]',
      ],
      ['today-reviews-skeleton'],
    )(played);
    // Cards gone over on the days before come back on days to come, not all of them today.
    const later = (): number[] =>
      [...played.canvasElement.querySelectorAll<HTMLElement>('[data-testid="fsrs-forecast-day"]')]
        .filter((day) => Number(day.dataset.day) > 0)
        .map((day) => Number(day.dataset.count));
    await waitFor(
      async () => {
        await expect(later()).toHaveLength(30);
        await expect(later().filter((count) => count > 0).length).toBeGreaterThan(0);
      },
      { timeout: SCREEN_TIMEOUT },
    );
  },
};

/**
 * Today's Reviews with the connection gone: the deck is a copy and says when it was saved,
 * one review waits to be sent, and one change that the server refused is told.
 */
export const OfflineCachedNotice: Story = {
  args: {
    route: { kind: 'reviewsToday', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
    extras: { offline: true },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'today-reviews-screen');
    const copy = await waitForTestId(canvasElement, 'offline-cached-notice');
    // 26 minutes before noon in Seoul, where the story's reader is.
    await expect(copy).toHaveTextContent('11:34');
    await waitForTestId(canvasElement, 'offline-refused');
    await waitForTestId(canvasElement, 'fsrs-offline-waiting');
  },
};

/**
 * Full FVOCI AppShell with the sidebar folded into the compact icon strip on
 * medium/expanded/wide viewports (and closed on compact phone viewports).
 */
export const ShellSidebarCollapsed: Story = {
  args: {
    route: { kind: 'todayHub' },
    diaryWrittenToday: false,
    sidebarState: 'collapsed',
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const shell = await waitForTestId(canvasElement, 'app-shell');
    await waitForTestId(canvasElement, 'today-hub-page');
    await waitForTestId(canvasElement, 'today-hub-cards');
    await expect(shell).toHaveAttribute('data-sidebar', 'closed');
    if (shell.dataset.stage !== 'compact') {
      const strip = await waitForTestId(canvasElement, 'sidebar-strip');
      await waitFor(() => expect(strip).toBeVisible(), { timeout: SCREEN_TIMEOUT });
    }
  },
};

/**
 * Full FVOCI AppShell with the slide-in navigation drawer and scrim open on
 * compact (`390×844`, `844×390`) and medium (`768×1024`) viewports, and the
 * persistent sidebar open on desktop viewports.
 */
export const ShellMobileDrawerOpen: Story = {
  args: {
    route: { kind: 'todayHub' },
    diaryWrittenToday: false,
    sidebarState: 'drawer-open',
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const shell = await waitForTestId(canvasElement, 'app-shell');
    const sidebar = await waitForTestId(canvasElement, 'sidebar');
    await waitForTestId(canvasElement, 'today-hub-page');
    await waitForTestId(canvasElement, 'today-hub-cards');
    const stage = shell.dataset.stage;
    if (stage === 'compact' || stage === 'medium') {
      await expect(shell).toHaveAttribute('data-sidebar', 'drawer');
      const scrim = await waitForTestId(canvasElement, 'sidebar-scrim');
      await waitFor(() => expect(scrim).toBeVisible(), { timeout: SCREEN_TIMEOUT });
      await waitFor(() => expect(sidebar).toBeVisible(), { timeout: SCREEN_TIMEOUT });
      const main = canvasElement.querySelector<HTMLElement>('#main-content');
      await expect(main).toHaveAttribute('inert', '');
    } else {
      await expect(shell).toHaveAttribute('data-sidebar', 'fixed');
      await waitFor(() => expect(sidebar).toBeVisible(), { timeout: SCREEN_TIMEOUT });
    }
  },
};
