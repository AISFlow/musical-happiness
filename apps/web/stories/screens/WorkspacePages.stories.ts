/**
 * Full-screen assembled Storybook stories for FVOCI workspace & personal
 * feature pages: `MyWork`, `KnowledgeGraph`, `Routines`, `Goals`, `MyTime`,
 * `PaperLibrary`, `PaperCompareMatrix`, `Catalog`, and `Reader`.
 */
import type { Meta, StoryObj } from '@storybook/svelte';
import { expect } from 'storybook/test';

import { m } from '$lib/i18n/paraglide/messages.js';

import { clickTrigger, storyLocale } from './actions.ts';
import { bi, STORY_GOAL_ID, STORY_TEAM_WS_ID } from './ids.ts';
import ScreenShell from './ScreenShell.svelte';
import { waitForScreenReady, waitForSelector, waitForTestId } from './wait.ts';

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
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'my-work-list');
    await waitForTestId(canvasElement, 'my-work-row');
    await expect(canvasElement.querySelector('[data-testid="my-work-partly"]')).toBeNull();
  },
};

/** Deterministic workspace Knowledge Graph linking roadmap cards, handbook pages, course units, and dev log entries. */
export const KnowledgeGraph: Story = {
  args: {
    route: { kind: 'graph', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'graph-page');
    await waitForSelector(canvasElement, '[data-has-graph="true"]');
    await expect(canvasElement.querySelector('[data-testid="graph-skeleton"]')).toBeNull();
    await expect(canvasElement.querySelector('[data-testid="graph-empty"]')).toBeNull();
  },
};

/** Daily & weekly habit routines with streaks, today checkmarks, metric logs, and shared team panel. */
export const Routines: Story = {
  args: {
    route: { kind: 'routines', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'routines-page');
    await waitForTestId(canvasElement, 'routine-card');
    await waitForTestId(canvasElement, 'routine-team-row');
    await waitForTestId(canvasElement, 'routine-new');
    await expect(canvasElement.querySelector('[data-testid="routines-skeleton"]')).toBeNull();
    await expect(canvasElement.querySelector('[data-testid="routines-empty"]')).toBeNull();
  },
};

/** Aligned workspace Goals & OKRs showing hierarchy, key-result progress bars, and check-in history. */
export const Goals: Story = {
  args: {
    route: { kind: 'goals', workspaceId: STORY_TEAM_WS_ID, goalId: STORY_GOAL_ID },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForSelector(canvasElement, '[data-testid="goals-page"][data-selected="true"]');
    await waitForTestId(canvasElement, 'goals-list');
    await waitForTestId(canvasElement, 'goal-card');
    await waitForTestId(canvasElement, 'goals-detail-pane');
    await expect(canvasElement.querySelector('[data-testid="goals-skeleton"]')).toBeNull();
  },
};

/** Personal My Time screen (`/me/time`) with active timer, daily summary breakdown, and recorded entries. */
export const MyTime: Story = {
  args: {
    route: { kind: 'meTime' },
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'my-time-screen');
    await waitForTestId(canvasElement, 'time-stop-timer-button');
    await waitForTestId(canvasElement, 'time-period-label');
    await waitForTestId(canvasElement, 'time-entry-list');
    await expect(canvasElement.querySelector('[data-testid="time-skeleton"]')).toBeNull();
  },
};

/** Workspace Paper Library with synthetic papers, citations/backlinks, and zero external PDF requests. */
export const PaperLibrary: Story = {
  args: {
    route: { kind: 'library', workspaceId: STORY_TEAM_WS_ID },
    workspaceId: STORY_TEAM_WS_ID,
    onReady: selectFirstPaperOnSplitPane,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'library-screen');
    await waitForTestId(canvasElement, 'library-items-list');
    await waitForTestId(canvasElement, 'library-item-row');
    await expect(canvasElement.querySelector('[data-testid="library-skeleton"]')).toBeNull();
  },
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
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'catalog-page');
    await waitForTestId(canvasElement, 'catalog-card');
    await waitForTestId(canvasElement, 'catalog-add-entry');
    await expect(canvasElement.querySelector('[data-testid="catalog-skeleton"]')).toBeNull();
  },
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
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'reader-screen');
    await waitForTestId(canvasElement, 'reader-card');
    await waitForTestId(canvasElement, 'reader-article');
    await expect(canvasElement.querySelector('[data-testid="reader-skeleton"]')).toBeNull();
  },
};
