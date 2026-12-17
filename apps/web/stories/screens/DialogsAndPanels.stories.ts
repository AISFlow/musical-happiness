import type { Meta, StoryObj } from '@storybook/svelte';
import { expect, waitFor } from 'storybook/test';

import { rememberRecent } from '../../src/app/recent-places.ts';
import type { Route } from '../../src/app/router.svelte.ts';

import {
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_DIARY_ID,
  STORY_PERSONAL_WS_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_VIEW_IDS,
  STORY_WIKI_PAGE_IDS,
} from './ids.ts';
import ScreenShell from './ScreenShell.svelte';
import { SCREEN_TIMEOUT, waitForScreenReady, waitForSelector, waitForTestId } from './wait.ts';

const KANBAN_ROUTE: Route = {
  kind: 'board',
  workspaceId: STORY_TEAM_WS_ID,
  boardId: STORY_BOARD_ID,
  viewId: STORY_VIEW_IDS.kanban,
};

const DIARY_ROUTE: Route = {
  kind: 'diary',
  workspaceId: STORY_PERSONAL_WS_ID,
  diaryId: STORY_DIARY_ID,
};

async function waitForDom<T extends Element = HTMLElement>(
  root: ParentNode,
  selector: string,
  timeout = 10_000,
): Promise<T> {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    const found = root.querySelector<T>(selector);
    if (found) return found;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  throw new Error(`Timed out waiting for ${selector}`);
}

async function clickTrigger(root: ParentNode, selector: string): Promise<void> {
  const trigger = await waitForDom(root, selector);
  trigger.click();
}

async function openViewMoreAction(root: HTMLElement, actionId: string): Promise<void> {
  await waitForDom(root, '[data-testid="board-page"]');
  const more = await waitForDom(root, '[data-testid="view-header"] [data-tool="more"]');
  more.dispatchEvent(
    new PointerEvent('pointerdown', {
      button: 0,
      ctrlKey: false,
      pointerType: 'mouse',
      bubbles: true,
    }),
  );
  await new Promise((resolve) => setTimeout(resolve, 30));
  if (!document.querySelector(`[data-action="${actionId}"]`)) {
    more.click();
  }
  const item = await waitForDom(document, `[data-action="${actionId}"]`);
  item.click();
}

const meta = {
  title: 'Screens/05 Dialogs & Panels',
  component: ScreenShell,
  tags: ['screen'],
  parameters: { layout: 'fullscreen', controls: { disable: true } },
  args: {
    route: KANBAN_ROUTE,
    workspaceId: STORY_TEAM_WS_ID,
  },
} satisfies Meta<typeof ScreenShell>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Search: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      rememberRecent(STORY_READER_ID, STORY_TEAM_WS_ID, {
        id: STORY_CARD_IDS.releaseChecklist,
        kind: 'card',
      });
      rememberRecent(STORY_READER_ID, STORY_TEAM_WS_ID, {
        id: STORY_WIKI_PAGE_IDS.architecture,
        kind: 'page',
      });
      await clickTrigger(root, '[data-testid="open-search"]');
      await waitForDom(document, '[data-testid="search-dialog"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'search-dialog');
    await waitForTestId(document, 'search-favorites');
    await waitForTestId(document, 'search-recent');
  },
};

export const SearchResults: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await clickTrigger(root, '[data-testid="open-search"]');
      const field = await waitForDom<HTMLInputElement>(document, '[data-testid="search-field"]');
      field.value = 'FVOCI';
      field.dispatchEvent(new Event('input', { bubbles: true }));
      await waitForDom(document, '[data-testid="search-hits"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'search-dialog');
    await waitForTestId(document, 'search-favorites');
    await waitForTestId(document, 'search-hits');
  },
};

export const Settings: Story = {
  args: {
    settingsOpen: true,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'settings-dialog');
  },
};

export const BoardShare: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await waitForDom(root, '[data-testid="board-page"]');
      await clickTrigger(root, '[data-testid="share-board"]');
      await waitForDom(document, '[data-testid="share-dialog"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'share-dialog');
    await waitForTestId(document, 'share-members');
    await waitForSelector(document, '[data-testid="share-dialog"] [data-testid="share-open"]');
  },
};

export const Trash: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await waitForDom(root, '[data-testid="board-page"]');
      await clickTrigger(root, '[data-testid="open-card-trash"]');
      await waitForDom(document, '[data-testid="card-trash"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'card-trash');
    await waitForTestId(document, 'trash-items');
  },
};

export const Members: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await clickTrigger(root, '[data-testid="open-people"]');
      await waitForDom(document, '[data-testid="people-dialog"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'people-dialog');
  },
};

export const AddContainer: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await clickTrigger(root, '[data-testid="add-board"]');
      await waitForDom(document, '[data-testid="template-picker"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'template-picker');
    await waitForTestId(document, 'empty-board');
    await waitForTestId(document, 'new-wiki');
    await waitForTestId(document, 'new-course');
    await waitForTestId(document, 'new-trip');
    await waitForTestId(document, 'templates');
  },
};

export const AddContainerPrivate: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await clickTrigger(root, '[data-testid="add-board"]');
      const radio = await waitForDom<HTMLInputElement>(
        document,
        '[data-testid="new-visibility-private"]',
      );
      radio.click();
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'template-picker');
    const radio = await waitForSelector<HTMLInputElement>(
      document,
      '[data-testid="new-visibility-private"]',
    );
    await expect(radio.checked).toBe(true);
  },
};

export const AddContainerPersonal: Story = {
  args: {
    route: DIARY_ROUTE,
    workspaceId: STORY_PERSONAL_WS_ID,
    onReady: async (root: HTMLElement) => {
      await clickTrigger(root, '[data-testid="add-board"]');
      await waitForDom(document, '[data-testid="template-picker"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'template-picker');
    await waitForTestId(document, 'new-diary');
  },
};

export const KeyboardShortcuts: Story = {
  args: {
    shortcutsOpen: true,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'shortcuts-dialog');
  },
};

export const BoardInsights: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await waitForDom(root, '[data-testid="board-page"]');
      const direct = root.querySelector<HTMLElement>(
        '[data-testid="view-header"] [data-tool="insights"]',
      );
      if (direct) direct.click();
      else await openViewMoreAction(root, 'insights');
      await waitForDom(document, '[data-testid="board-insights"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'board-insights');
    await waitForTestId(document, 'insights-kpis');
  },
};

export const BoardAutomations: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await openViewMoreAction(root, 'automations');
      await waitForDom(document, '[data-testid="automations"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'automations');
    await waitFor(
      async () => {
        const rules = document.querySelectorAll('[data-testid="automation-rule"]');
        await expect(rules.length).toBeGreaterThanOrEqual(2);
      },
      { timeout: SCREEN_TIMEOUT },
    );
  },
};

export const Notifications: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await clickTrigger(root, '[data-testid="open-notifications"]');
      await waitForDom(document, '[data-testid="notifications"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'notifications');
    await waitForTestId(document, 'notification-tabs');
  },
};
