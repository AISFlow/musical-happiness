/**
 * Full-screen assembled Storybook stories for all 7 FVOCI board views
 * (`Kanban`, `Table`, `Calendar`, `Gallery`, `Gantt`, `Canvas`, `Map`)
 * plus the routed `OpenCard` dialog (`BoardCardDialog`).
 */
import type { Meta, StoryObj } from '@storybook/svelte';
import { expect, waitFor } from 'storybook/test';

import { clickTrigger, refuseFullScreen, storyLocale } from './actions.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_EFFORT_IDS,
  STORY_TEAM_WS_ID,
  STORY_VIEW_IDS,
} from './ids.ts';
import ScreenShell from './ScreenShell.svelte';
import { STORY_CANVAS_FRAMES } from './seed-canvas.ts';
import { SCREEN_TIMEOUT, waitForScreenReady, waitForSelector, waitForTestId } from './wait.ts';

function boardRoute(viewId: string, cardId?: string) {
  return {
    kind: 'board' as const,
    workspaceId: STORY_TEAM_WS_ID,
    boardId: STORY_BOARD_ID,
    viewId,
    ...(cardId ? { cardId } : {}),
  };
}

const meta = {
  title: 'Screens/02 Board Views & Card',
  component: ScreenShell,
  tags: ['screen'],
  parameters: { layout: 'fullscreen', controls: { disable: true } },
} satisfies Meta<typeof ScreenShell>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Kanban board view showing pane column breakpoints (`544` / `704` / `992`) across viewports. */
export const Kanban: Story = {
  args: {
    route: boardRoute(STORY_VIEW_IDS.kanban),
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'board-page');
    await waitForTestId(canvasElement, 'kanban');
    await waitForTestId(canvasElement, 'kanban-board');
    await waitForSelector(canvasElement, `[data-card="${STORY_CARD_IDS.releaseChecklist}"]`);
  },
};

/**
 * Table board view with status-grouped rows, property columns, and sticky summary footer: a
 * rollup of the effort of the cards a card depends on, and a formula that adds its own.
 */
export const Table: Story = {
  args: {
    route: boardRoute(STORY_VIEW_IDS.table),
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'board-page');
    await waitForTestId(canvasElement, 'table-view');
    await waitForTestId(canvasElement, 'table');
    await waitForSelector(canvasElement, `[data-card="${STORY_CARD_IDS.releaseChecklist}"]`);
    await waitForSelector(canvasElement, '[data-row="calculations"]');
    const effortOf = (cardId: string): (string | undefined)[] =>
      Object.values(STORY_EFFORT_IDS).map((id) =>
        canvasElement
          .querySelector(`[data-card="${cardId}"] [data-col="${id}"]`)
          ?.textContent.trim(),
      );
    await waitFor(
      async () => {
        // The number a text begins with counts: three days before the four of the queue, seven in all.
        await expect(effortOf(STORY_CARD_IDS.releaseChecklist)).toEqual([
          bi(storyLocale(), '3 days', '3일'),
          '',
          '3',
        ]);
        await expect(effortOf(STORY_CARD_IDS.offlineSync)).toEqual(['4', '3', '7']);
      },
      { timeout: SCREEN_TIMEOUT },
    );
  },
};

/** Calendar board view anchored at Nov 2026 (`STORY_NOW`) with undated card counter badge. */
export const Calendar: Story = {
  args: {
    route: boardRoute(STORY_VIEW_IDS.calendar),
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'board-page');
    const calendar = await waitForTestId(canvasElement, 'calendar');
    await waitForTestId(canvasElement, 'calendar-toolbar');
    const undated = await waitForTestId(canvasElement, 'calendar-undated');
    await expect(calendar).toHaveAttribute('data-month', '2026-11');
    await waitFor(() => expect(calendar.dataset.layout).toBeTruthy(), { timeout: SCREEN_TIMEOUT });
    await expect(undated.textContent).toContain('1');
  },
};

/** Gallery board view displaying responsive auto-fill card tiles and properties. */
export const Gallery: Story = {
  args: {
    route: boardRoute(STORY_VIEW_IDS.gallery),
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'board-page');
    await waitForTestId(canvasElement, 'gallery');
    await waitForTestId(canvasElement, 'gallery-grid');
    await waitForSelector(canvasElement, `[data-card="${STORY_CARD_IDS.releaseChecklist}"]`);
  },
};

/** Gantt timeline view with grouped bars, dependency arrows, milestone diamond, and undated count. */
export const Gantt: Story = {
  args: {
    route: boardRoute(STORY_VIEW_IDS.gantt),
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'board-page');
    const gantt = await waitForTestId(canvasElement, 'gantt');
    await expect(Number(gantt.dataset.edges ?? '0')).toBeGreaterThan(0);
    await waitForSelector(canvasElement, `[data-bar="${STORY_CARD_IDS.releaseChecklist}"]`);
    await waitForSelector(canvasElement, `[data-bar="${STORY_CARD_IDS.fieldAudit}"]`);
  },
};

/**
 * Spatial canvas view: cards with their dependency arrows among numbered frames, sticky
 * notes, shapes, a wiki page and a paper, joined by labeled connectors.
 */
export const Canvas: Story = {
  args: {
    route: boardRoute(STORY_VIEW_IDS.canvas),
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'board-page');
    await waitForTestId(canvasElement, 'canvas');
    await waitForTestId(canvasElement, 'canvas-surface');
    await waitForTestId(canvasElement, 'canvas-toolbar');
    await waitForSelector(canvasElement, `[data-canvas-card="${STORY_CARD_IDS.releaseChecklist}"]`);
    await waitForSelector(canvasElement, '[data-canvas-arrow]');
    for (const kind of ['frame', 'sticky', 'shape', 'reference']) {
      await waitForSelector(canvasElement, `.svelte-flow__node-${kind}`);
    }
    await waitForTestId(canvasElement, 'canvas-edge-label');
    await waitForTestId(canvasElement, 'canvas-reference-open');
  },
};

/** The frames of the canvas presented as the slides of a talk, gone on to the second of three. */
export const CanvasPresentation: Story = {
  args: {
    route: boardRoute(STORY_VIEW_IDS.canvas),
    workspaceId: STORY_TEAM_WS_ID,
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="canvas-present"]', signal);
      await clickTrigger(root, '[data-testid="canvas-slide-next"]:enabled', signal);
    },
  },
  beforeEach: refuseFullScreen,
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'canvas-presentation');
    const slide = await waitForTestId(canvasElement, 'canvas-slide');
    await expect(slide.textContent).toContain(`2`);
    const jump = await waitForSelector<HTMLSelectElement>(
      canvasElement,
      '[data-testid="canvas-slide-jump"]',
    );
    await expect(jump.options.length).toBe(STORY_CANVAS_FRAMES);
    await expect(await waitForTestId(canvasElement, 'canvas-slide-previous')).toBeEnabled();
  },
};

/** Offline Map board view listing geotagged cards and multi-stop routes with zero tile requests. */
export const Map: Story = {
  args: {
    route: boardRoute(STORY_VIEW_IDS.map),
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'board-page');
    await waitForTestId(canvasElement, 'board-map-view');
    await waitForTestId(canvasElement, 'board-map-fallback');
    await waitForTestId(canvasElement, 'board-map-summary');
    await waitForTestId(canvasElement, 'board-map-card');
  },
};

/**
 * Open card routed over Kanban (`BoardCardDialog`): renders full-screen on
 * compact (`390×844`, `844×390`), side panel on medium (`768×1024`), and
 * centered dialog on expanded/wide (`1024×768`, `1440×900`, `1920×1080`).
 */
export const OpenCard: Story = {
  args: {
    route: boardRoute(STORY_VIEW_IDS.kanban, STORY_CARD_IDS.releaseChecklist),
    workspaceId: STORY_TEAM_WS_ID,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const shell = await waitForTestId(canvasElement, 'app-shell');
    await waitForTestId(canvasElement, 'board-page');
    await waitForTestId(canvasElement, 'kanban-board');
    const doc = canvasElement.ownerDocument;
    const dialog = await waitForTestId(doc, 'card-dialog');
    await waitFor(() => expect(dialog).toBeVisible(), { timeout: SCREEN_TIMEOUT });
    await waitForTestId(doc, 'card-article');
    await waitForTestId(doc, 'card-location-bar');
    const stage = shell.dataset.stage;
    const expectedFrame = stage === 'compact' ? 'full' : stage === 'medium' ? 'panel' : 'dialog';
    await expect(dialog).toHaveAttribute('data-frame', expectedFrame);
  },
};
