import type { Meta, StoryObj } from '@storybook/svelte';
import { expect, waitFor } from 'storybook/test';

import { rememberRecent } from '../../src/app/recent-places.ts';
import type { Route } from '../../src/app/router.svelte.ts';

import { clickTrigger, openViewMoreAction, storyLocale, typeInto } from './actions.ts';
import {
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_DIARY_ID,
  STORY_PERSONAL_WS_ID,
  STORY_READER_ID,
  STORY_RNR_BOARD_ID,
  STORY_RNR_VIEW_ID,
  STORY_TEAM_WS_ID,
  STORY_VIEW_IDS,
  STORY_WIKI_PAGE_IDS,
} from './ids.ts';
import ScreenShell from './ScreenShell.svelte';
import { storyQuestion } from './story-assistant.ts';
import { SCREEN_TIMEOUT, waitForScreenReady, waitForSelector, waitForTestId } from './wait.ts';

const KANBAN_ROUTE: Route = {
  kind: 'board',
  workspaceId: STORY_TEAM_WS_ID,
  boardId: STORY_BOARD_ID,
  viewId: STORY_VIEW_IDS.kanban,
};

const REVISION_ROUTE: Route = {
  kind: 'board',
  workspaceId: STORY_TEAM_WS_ID,
  boardId: STORY_RNR_BOARD_ID,
  viewId: STORY_RNR_VIEW_ID,
};

const DIARY_ROUTE: Route = {
  kind: 'diary',
  workspaceId: STORY_PERSONAL_WS_ID,
  diaryId: STORY_DIARY_ID,
};

/** Asks the assistant of the workspace, and waits for the answer with its sources. */
async function askAssistant(root: HTMLElement, signal: AbortSignal): Promise<void> {
  await clickTrigger(root, '[data-testid="open-workspace-ai"]', signal);
  const question = storyQuestion(storyLocale());
  await typeInto(document, '[data-testid="workspace-ai-input"]', question, signal);
  await clickTrigger(document, '[data-testid="workspace-ai-submit"]:enabled', signal);
  await waitForSelector(document, '[data-testid="workspace-ai-sources"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      rememberRecent(STORY_READER_ID, STORY_TEAM_WS_ID, {
        id: STORY_CARD_IDS.releaseChecklist,
        kind: 'card',
      });
      rememberRecent(STORY_READER_ID, STORY_TEAM_WS_ID, {
        id: STORY_WIKI_PAGE_IDS.architecture,
        kind: 'page',
      });
      await clickTrigger(root, '[data-testid="open-search"]', signal);
      await waitForSelector(document, '[data-testid="search-dialog"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="open-search"]', signal);
      await typeInto(document, '[data-testid="search-field"]', 'FVOCI', signal);
      await waitForSelector(document, '[data-testid="search-hits"]', signal);
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'search-dialog');
    await waitForTestId(document, 'search-favorites');
    await waitForTestId(document, 'search-hits');
  },
};

/** The command palette (`>`): what to create, where to go, the views of the board, and the theme. */
export const CommandPaletteActions: Story = {
  args: {
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await waitForSelector(root, '[data-testid="board-page"]', signal);
      await clickTrigger(root, '[data-testid="open-search"]', signal);
      await typeInto(document, '[data-testid="search-field"]', '>', signal);
      await waitForSelector(document, '[data-testid="command-create"]', signal);
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'search-dialog');
    for (const group of ['create', 'go', 'views', 'look']) {
      const commands = await waitForTestId(document, `command-${group}`);
      await expect(commands.querySelectorAll('[role="option"]').length).toBeGreaterThan(0);
    }
  },
};

export const Settings: Story = {
  args: {
    settingsOpen: true,
    onReady: async (_root: HTMLElement, signal: AbortSignal) => {
      await waitForTestId(document, 'settings-dialog', signal);
      await waitForTestId(document, 'account-settings-nav', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await waitForSelector(root, '[data-testid="board-page"]', signal);
      await clickTrigger(root, '[data-testid="share-board"]', signal);
      await waitForSelector(document, '[data-testid="share-dialog"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await waitForSelector(root, '[data-testid="board-page"]', signal);
      await clickTrigger(root, '[data-testid="open-card-trash"]', signal);
      await waitForSelector(document, '[data-testid="card-trash"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="open-people"]', signal);
      await waitForSelector(document, '[data-testid="people-dialog"]', signal);
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'people-dialog');
  },
};

export const AddContainer: Story = {
  args: {
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="add-board"]', signal);
      await waitForSelector(document, '[data-testid="template-picker"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="add-board"]', signal);
      const tab = await waitForSelector<HTMLButtonElement>(
        document,
        '[data-testid="new-tab-templates"]',
        signal,
      );
      tab.click();
      await waitForSelector(document, '[data-testid="templates"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="add-board"]', signal);
      const tab = await waitForSelector<HTMLButtonElement>(
        document,
        '[data-testid="new-tab-kits"]',
        signal,
      );
      tab.click();
      await waitForSelector(document, '[data-testid="starter-templates"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="add-board"]', signal);
      const radio = await waitForSelector<HTMLInputElement>(
        document,
        '[data-testid="new-visibility-private"]',
        signal,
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="add-board"]', signal);
      await waitForSelector(document, '[data-testid="template-picker"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await waitForSelector(root, '[data-testid="board-page"]', signal);
      const direct = root.querySelector<HTMLElement>(
        '[data-testid="view-header"] [data-tool="insights"]',
      );
      if (direct) direct.click();
      else await openViewMoreAction(root, 'insights', signal);
      await waitForSelector(document, '[data-testid="board-insights"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await openViewMoreAction(root, 'automations', signal);
      await waitForSelector(document, '[data-testid="automations"]', signal);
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
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await clickTrigger(root, '[data-testid="open-notifications"]', signal);
      await waitForSelector(document, '[data-testid="notifications"]', signal);
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(document, 'notifications');
    await waitForTestId(document, 'notification-tabs');
  },
};

/**
 * The R&R studio on the board of a journal revision: how far the answers to each reviewer
 * are, and every item with its stage, the ones nobody has answered yet told apart.
 */
export const AcademicRnrStudio: Story = {
  args: {
    route: REVISION_ROUTE,
    extras: { revisionBoard: true },
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await openViewMoreAction(root, 'rnr-studio', signal);
      await waitForSelector(document, '[data-testid="rnr-studio"]', signal);
      await clickTrigger(
        document,
        '[data-testid="rnr-studio"] [role="tab"][data-value="matrix"]',
        signal,
      );
      await waitForSelector(document, '[data-testid="rnr-entry-no-response"]', signal);
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const studio = await waitForTestId(document, 'rnr-studio');
    const entries = [...studio.querySelectorAll<HTMLElement>('[data-testid="rnr-entry"]')];
    await expect(entries.map((entry) => entry.dataset.code)).toEqual([
      'E.1',
      'R1.1',
      'R1.2',
      'R2.1',
      'R2.2',
    ]);
    await expect((await waitForTestId(studio, 'rnr-progress-reviewer1')).textContent).toContain(
      '1/2',
    );
    await expect(studio.querySelectorAll('[data-testid="rnr-entry-no-response"]').length).toBe(2);
  },
};

/** The workspace's AI answers a question from a card, a page, a unit and a paper, each cited. */
export const AiCopilotBriefing: Story = {
  args: {
    extras: { assistant: true },
    onReady: askAssistant,
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const dialog = await waitForTestId(document, 'workspace-ai-dialog');
    for (const index of [1, 2, 3, 4]) {
      await waitForTestId(dialog, `ai-qa-cite-${index}`);
      await waitForTestId(dialog, `ai-qa-source-${index}`);
    }
    await waitForTestId(dialog, 'workspace-ai-save');
  },
};

/** The same answer as it is kept: a page of a wiki with its title, its wiki and its references. */
export const AiCopilotSaveBriefing: Story = {
  args: {
    extras: { assistant: true },
    onReady: async (root: HTMLElement, signal: AbortSignal) => {
      await askAssistant(root, signal);
      await clickTrigger(document, '[data-testid="workspace-ai-save"]', signal);
      await waitForSelector(document, '[data-testid="ai-page-form"]', signal);
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const form = await waitForTestId(document, 'ai-page-form');
    const title = await waitForSelector<HTMLInputElement>(form, '[data-testid="ai-page-title"]');
    await expect(title.value).toContain('FVOCI');
    await expect((await waitForTestId(form, 'ai-page-preview')).textContent).toContain(
      'kim2026localfirst',
    );
    await expect(await waitForTestId(form, 'ai-page-submit')).toBeEnabled();
  },
};
