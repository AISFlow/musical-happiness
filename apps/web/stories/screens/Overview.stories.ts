import type { Meta, StoryObj } from '@storybook/svelte';
import { expect, waitFor } from 'storybook/test';

import ViewportOverview from './ViewportOverview.svelte';
import { STORY_VIEWPORTS } from './viewports.ts';

const SCREEN_STORY_OPTIONS = [
  'screens-01-today-shell--today-all',
  'screens-01-today-shell--today-learning',
  'screens-01-today-shell--today-reviews',
  'screens-01-today-shell--offline-cached-notice',
  'screens-01-today-shell--shell-sidebar-collapsed',
  'screens-01-today-shell--shell-mobile-drawer-open',
  'screens-02-board-views-card--kanban',
  'screens-02-board-views-card--table',
  'screens-02-board-views-card--calendar',
  'screens-02-board-views-card--gallery',
  'screens-02-board-views-card--gantt',
  'screens-02-board-views-card--canvas',
  'screens-02-board-views-card--canvas-presentation',
  'screens-02-board-views-card--map',
  'screens-02-board-views-card--open-card',
  'screens-03-wiki-course-journal-diary-trip--wiki-reading',
  'screens-03-wiki-course-journal-diary-trip--wiki-mobile-tree-drawer',
  'screens-03-wiki-course-journal-diary-trip--wiki-slide-show',
  'screens-03-wiki-course-journal-diary-trip--course',
  'screens-03-wiki-course-journal-diary-trip--journal',
  'screens-03-wiki-course-journal-diary-trip--three-year-diary',
  'screens-03-wiki-course-journal-diary-trip--trip',
  'screens-03-wiki-course-journal-diary-trip--trip-expenses-budget',
  'screens-03-wiki-course-journal-diary-trip--trip-passport',
  'screens-03-wiki-course-journal-diary-trip--trip-empty',
  'screens-04-workspace-personal-pages--my-work',
  'screens-04-workspace-personal-pages--knowledge-graph',
  'screens-04-workspace-personal-pages--routines',
  'screens-04-workspace-personal-pages--goals',
  'screens-04-workspace-personal-pages--my-time',
  'screens-04-workspace-personal-pages--paper-library',
  'screens-04-workspace-personal-pages--paper-compare-matrix',
  'screens-04-workspace-personal-pages--catalog',
  'screens-04-workspace-personal-pages--reader',
  'screens-05-dialogs-panels--search',
  'screens-05-dialogs-panels--search-results',
  'screens-05-dialogs-panels--command-palette-actions',
  'screens-05-dialogs-panels--settings',
  'screens-05-dialogs-panels--board-share',
  'screens-05-dialogs-panels--trash',
  'screens-05-dialogs-panels--members',
  'screens-05-dialogs-panels--add-container',
  'screens-05-dialogs-panels--add-container-templates',
  'screens-05-dialogs-panels--add-container-kits',
  'screens-05-dialogs-panels--add-container-private',
  'screens-05-dialogs-panels--add-container-personal',
  'screens-05-dialogs-panels--keyboard-shortcuts',
  'screens-05-dialogs-panels--board-insights',
  'screens-05-dialogs-panels--board-automations',
  'screens-05-dialogs-panels--notifications',
  'screens-05-dialogs-panels--academic-rnr-studio',
  'screens-05-dialogs-panels--ai-copilot-briefing',
  'screens-05-dialogs-panels--ai-copilot-save-briefing',
  'screens-06-account-public-admin--sign-in',
  'screens-06-account-public-admin--verify-email',
  'screens-06-account-public-admin--confirm-email',
  'screens-06-account-public-admin--password-forgot',
  'screens-06-account-public-admin--password-reset',
  'screens-06-account-public-admin--revert-email',
  'screens-06-account-public-admin--own-space-locked',
  'screens-06-account-public-admin--empty-workspace',
  'screens-06-account-public-admin--not-found-404',
  'screens-06-account-public-admin--organization-admin',
  'screens-06-account-public-admin--operator-admin',
  'screens-06-account-public-admin--migration-hub',
  'screens-06-account-public-admin--document-studio',
  'screens-06-account-public-admin--public-site',
  'screens-06-account-public-admin--intake-form',
  'screens-06-account-public-admin--booking-page',
  'screens-06-account-public-admin--shared-wiki',
  'screens-06-account-public-admin--shared-journal',
  'screens-06-account-public-admin--shared-trip',
  'screens-07-study-planner-2-0-flows--course-schedule-planner',
  'screens-07-study-planner-2-0-flows--course-schedule-redistribute',
  'screens-07-study-planner-2-0-flows--course-bulk-lecture-dialog',
  'screens-07-study-planner-2-0-flows--my-work-triage',
  'screens-07-study-planner-2-0-flows--catalog-recap',
  'screens-07-study-planner-2-0-flows--board-automations-dry-run',
  'screens-07-study-planner-2-0-flows--migration-readiness',
  'screens-07-study-planner-2-0-flows--journal-filter-matrix',
  'screens-07-study-planner-2-0-flows--journal-templates',
] as const;

const meta = {
  title: 'Screens/00 Overview (6 Viewports)',
  component: ViewportOverview,
  tags: ['overview'],
  parameters: { layout: 'fullscreen' },
  argTypes: {
    storyId: {
      control: { type: 'select' },
      options: [...SCREEN_STORY_OPTIONS],
      description: 'Story ID framed inside all 6 FVOCI viewports',
    },
  },
  args: {
    storyId: SCREEN_STORY_OPTIONS[0],
  },
} satisfies Meta<typeof ViewportOverview>;

export default meta;
type Story = StoryObj<typeof meta>;

export const SixViewports: Story = {
  play: async ({ canvasElement, args }) => {
    await waitFor(
      async () => {
        const frames = canvasElement.querySelectorAll<HTMLIFrameElement>(
          'iframe[data-overview-viewport]',
        );
        await expect(frames.length).toBe(STORY_VIEWPORTS.length);
        for (const frame of frames) {
          const doc = frame.contentDocument;
          await expect(doc).not.toBeNull();
          if (doc?.body.classList.contains('sb-show-errordisplay')) {
            throw new Error(`Overview frame ${frame.dataset.overviewViewport} hit error display`);
          }
          await expect(doc?.documentElement.dataset.storyFinished).toBe(args.storyId);
          await expect(doc?.documentElement.dataset.storyResult).toBe('success');
        }
      },
      { timeout: 20_000 },
    );
  },
};
