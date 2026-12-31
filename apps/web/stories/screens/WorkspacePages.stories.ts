/**
 * Full-screen assembled Storybook stories for FVOCI workspace & personal
 * feature pages: `MyWork`, `KnowledgeGraph`, `Routines`, `Goals`, `MyTime`,
 * `PaperLibrary`, `PaperCompareMatrix`, `Catalog`, and `Reader`.
 */
import type { Meta, StoryObj } from '@storybook/svelte';
import { expect, waitFor } from 'storybook/test';

import { m } from '$lib/i18n/paraglide/messages.js';

import { clickTrigger, storyLocale } from './actions.ts';
import { seeForecast, seeHighlights } from './flow-steps.ts';
import { bi, STORY_GOAL_ID, STORY_TEAM_WS_ID } from './ids.ts';
import ScreenShell from './ScreenShell.svelte';
import {
  SCREEN_TIMEOUT,
  shows,
  waitForScreenReady,
  waitForSelector,
  waitForTestId,
} from './wait.ts';

async function selectFirstPaperOnSplitPane(root: HTMLElement, signal: AbortSignal): Promise<void> {
  const firstRow = await waitForTestId(root, 'library-item-row', signal);
  if (window.matchMedia('(min-width: 48rem)').matches) {
    firstRow.click();
    await waitForTestId(root, 'library-detail-title', signal);
  }
}

const meta = {
  title: 'Screens/04 Workspace & Personal Pages',
  component: ScreenShell,
  tags: ['screen'],
  parameters: { layout: 'fullscreen', controls: { disable: true } },
} satisfies Meta<typeof ScreenShell>;

export default meta;
type Story = StoryObj<typeof meta>;

/** The reader's cards of every board of the workspace: lenses with counts, KPIs, and rows with quick actions. */
export const MyWork: Story = {
  args: {
    route: { kind: 'my-work', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: shows(['my-work-list', 'my-work-row'], ['my-work-partly']),
};

/** Deterministic workspace Knowledge Graph linking roadmap cards, handbook pages, course units, and dev log entries. */
export const KnowledgeGraph: Story = {
  args: {
    route: { kind: 'graph', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: shows(['graph-page', '[data-has-graph="true"]'], ['graph-skeleton', 'graph-empty']),
};

/** Daily & weekly habit routines with streaks, today checkmarks, metric logs, and shared team panel. */
export const Routines: Story = {
  args: {
    route: { kind: 'routines', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async (played) => {
    await shows(
      ['routines-page', 'routine-card', 'routine-team-row', 'routine-new', 'routine-consistency'],
      ['routines-skeleton', 'routines-empty'],
    )(played);
    // The twelve weeks before the story's: how much of each routine was kept in them, and the
    // run it is in. Without those weeks the days of this one alone are a few in a hundred.
    const kept = (percent: number, run: number): string =>
      [
        m.routine_consistency_rate({ percent }),
        m.routine_consistency_run({ count: run }),
        m.routine_consistency_longest({ count: run }),
      ].join(' · ');
    const said = (): string[] =>
      [...played.canvasElement.querySelectorAll('[data-testid="routine-consistency-summary"]')].map(
        (summary) => summary.textContent.trim(),
      );
    await waitFor(() => expect(said()).toEqual([kept(90, 6), kept(56, 4), kept(91, 1)]), {
      timeout: SCREEN_TIMEOUT,
    });
  },
};

/** Aligned workspace Goals & OKRs showing hierarchy, key-result progress bars, and check-in history. */
export const Goals: Story = {
  args: {
    route: { kind: 'goals', workspaceId: STORY_TEAM_WS_ID, goalId: STORY_GOAL_ID },
    workspaceId: STORY_TEAM_WS_ID,
    onReady: seeForecast,
  },
  play: shows(
    [
      '[data-testid="goals-page"][data-selected="true"]',
      'goals-list',
      'goal-card',
      'goals-detail-pane',
      'goal-forecast',
      'goal-linked',
    ],
    ['goals-skeleton'],
  ),
};

/** Personal My Time screen (`/me/time`) with active timer, daily summary breakdown, and recorded entries. */
export const MyTime: Story = {
  args: {
    route: { kind: 'meTime' },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: shows(
    ['my-time-screen', 'time-stop-timer-button', 'time-period-label', 'time-entry-list'],
    ['time-skeleton'],
  ),
};

/** Workspace Paper Library with synthetic papers, citations/backlinks, and zero external PDF requests. */
export const PaperLibrary: Story = {
  args: {
    route: { kind: 'library', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
    onReady: selectFirstPaperOnSplitPane,
  },
  play: shows(['library-screen', 'library-items-list', 'library-item-row'], ['library-skeleton']),
};

/** Three papers of the library side by side: who, when, where, and what the reader marked in each. */
export const PaperCompareMatrix: Story = {
  args: {
    route: { kind: 'library', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await waitForSelector(root, '[data-testid="library-items-list"]', signal);
      for (const pick of root.querySelectorAll<HTMLElement>(
        '[data-testid="library-compare-pick"]',
      )) {
        pick.click();
      }
      await clickTrigger(root, '[data-testid="library-compare-open"]:enabled', signal);
      // Saving is offered once the marks of every paper are read.
      await waitForSelector(document, '[data-testid="library-compare-csv"]:enabled', signal);
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const matrix = await waitForTestId(document, 'library-compare-matrix');
    const cited = [...matrix.querySelectorAll('tbody th')].map((head) => head.textContent.trim());
    await expect(cited).toEqual(['kim2026localfirst', 'lee2025hybrid', 'rivera2026fsrs']);
    // What the reader marked, in the row of its paper: two highlights, one with a comment.
    const heads = [...matrix.querySelectorAll('thead th')].map((head) => head.textContent.trim());
    const row = [...matrix.querySelectorAll('tbody tr')].find(
      (one) => one.querySelector('th[scope="row"]')?.textContent.trim() === 'kim2026localfirst',
    );
    const cells = row?.querySelectorAll('th, td');
    const cellOf = (name: string): string | undefined => cells?.[heads.indexOf(name)]?.textContent;
    await expect(cellOf(m.library_compare_highlights())).toBe('2');
    await expect(cellOf(m.library_compare_notes())).toContain(
      bi(storyLocale(), 'Use for the offline queue.', '오프라인 큐 설계에 쓴다.'),
    );
    await expect(document.querySelector('[data-testid="library-compare-failed"]')).toBeNull();
  },
};

/** Workspace Catalog hub with shelves, rated & tagged collection entries, and annual recap (zero remote covers). */
export const Catalog: Story = {
  args: {
    route: { kind: 'catalog', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: shows(['catalog-page', 'catalog-card', 'catalog-add-entry'], ['catalog-skeleton']),
};

/** Workspace RSS & clipped Reader with foldered feeds, article list, open Markdown body, and highlight. */
export const Reader: Story = {
  args: {
    route: {
      kind: 'reader',
      workspaceId: STORY_TEAM_WS_ID,
      readerItemId: 'reader-item-1',
    },
    workspaceId: STORY_TEAM_WS_ID,
    onReady: seeHighlights,
  },
  play: shows(
    ['reader-screen', 'reader-card', 'reader-article', 'reader-filter-green', 'reader-send-open'],
    ['reader-skeleton'],
  ),
};
