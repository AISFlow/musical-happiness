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

async function clickTrigger(root: ParentNode, selector: string): Promise<void> {
  const trigger = await waitForSelector(root, selector);
  trigger.click();
}

async function openViewMoreAction(root: HTMLElement, actionId: string): Promise<void> {
  await waitForSelector(root, '[data-testid="board-page"]');
  const more = await waitForSelector(root, '[data-testid="view-header"] [data-tool="more"]');
  if (more.getAttribute('aria-haspopup') === 'dialog') {
    more.click();
  } else {
    more.dispatchEvent(
      new PointerEvent('pointerdown', {
        button: 0,
        ctrlKey: false,
        pointerType: 'mouse',
        bubbles: true,
      }),
    );
  }
  const item = await waitForSelector(document, `[data-action="${actionId}"]`);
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
      await waitForSelector(document, '[data-testid="search-dialog"]');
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
      const field = await waitForSelector<HTMLInputElement>(
        document,
        '[data-testid="search-field"]',
      );
      field.value = 'FVOCI';
      field.dispatchEvent(new Event('input', { bubbles: true }));
      await waitForSelector(document, '[data-testid="search-hits"]');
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
    onReady: async () => {
      await waitForTestId(document, 'settings-dialog');
      await waitForTestId(document, 'account-settings-nav');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'settings-dialog');
    await waitForTestId(document, 'account-settings-nav');
  },
};

export const BoardShare: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await waitForSelector(root, '[data-testid="board-page"]');
      await clickTrigger(root, '[data-testid="share-board"]');
      await waitForSelector(document, '[data-testid="share-dialog"]');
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
      await waitForSelector(root, '[data-testid="board-page"]');
      await clickTrigger(root, '[data-testid="open-card-trash"]');
      await waitForSelector(document, '[data-testid="card-trash"]');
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
      await waitForSelector(document, '[data-testid="people-dialog"]');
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
      await waitForSelector(document, '[data-testid="template-picker"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'template-picker');
    await waitForTestId(document, 'new-tab-blank');
    await waitForTestId(document, 'empty-board');
    await waitForTestId(document, 'new-wiki');
    await waitForTestId(document, 'new-course');
    await waitForTestId(document, 'new-trip');
    await expect(document.querySelector('[data-testid="templates"]')).toBeNull();
  },
};

export const AddContainerTemplates: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await clickTrigger(root, '[data-testid="add-board"]');
      const tab = await waitForSelector<HTMLButtonElement>(
        document,
        '[data-testid="new-tab-templates"]',
      );
      tab.click();
      await waitForSelector(document, '[data-testid="templates"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'template-picker');
    await waitForTestId(document, 'templates');
  },
};

export const AddContainerKits: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await clickTrigger(root, '[data-testid="add-board"]');
      const tab = await waitForSelector<HTMLButtonElement>(
        document,
        '[data-testid="new-tab-kits"]',
      );
      tab.click();
      await waitForSelector(document, '[data-testid="starter-templates"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'template-picker');
    await waitForTestId(document, 'starter-templates');
  },
};

export const AddContainerPrivate: Story = {
  args: {
    onReady: async (root: HTMLElement) => {
      await clickTrigger(root, '[data-testid="add-board"]');
      const radio = await waitForSelector<HTMLInputElement>(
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
      await waitForSelector(document, '[data-testid="template-picker"]');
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
      await waitForSelector(root, '[data-testid="board-page"]');
      const direct = root.querySelector<HTMLElement>(
        '[data-testid="view-header"] [data-tool="insights"]',
      );
      if (direct) direct.click();
      else await openViewMoreAction(root, 'insights');
      await waitForSelector(document, '[data-testid="board-insights"]');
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
      await waitForSelector(document, '[data-testid="automations"]');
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
      await waitForSelector(document, '[data-testid="notifications"]');
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'notifications');
    await waitForTestId(document, 'notification-tabs');
  },
};
