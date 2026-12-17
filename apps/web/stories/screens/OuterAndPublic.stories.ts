import type { Meta, StoryObj } from '@storybook/svelte';

import {
  STORY_PERSONAL_WS_ID,
  STORY_STUDIO_FILE_ID,
  STORY_TEAM_WS_ID,
  STORY_WIKI_ID,
} from './ids.ts';
import OuterScreen from './OuterScreen.svelte';
import { waitForScreenReady, waitForSelector, waitForTestId } from './wait.ts';

const meta = {
  title: 'Screens/06 Account, Public & Admin',
  component: OuterScreen,
  tags: ['screen'],
  parameters: { layout: 'fullscreen', controls: { disable: true } },
  args: {
    screen: 'sign-in',
  },
} satisfies Meta<typeof OuterScreen>;

export default meta;
type Story = StoryObj<typeof meta>;

export const SignIn: Story = {
  args: { screen: 'sign-in' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'sign-in-form');
  },
};

export const VerifyEmail: Story = {
  args: { screen: 'verify-email' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'verify-request-form');
  },
};

export const ConfirmEmail: Story = {
  args: { screen: 'confirm-email' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'confirm-email');
    await waitForTestId(canvasElement, 'confirm-email-submit');
  },
};

export const PasswordForgot: Story = {
  args: { screen: 'password-forgot' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'request-password-form');
  },
};

export const PasswordReset: Story = {
  args: { screen: 'password-reset' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'reset-password-form');
  },
};

export const RevertEmail: Story = {
  args: { screen: 'revert-email' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'revert-email');
    await waitForTestId(canvasElement, 'revert-email-submit');
  },
};

export const OwnSpaceLocked: Story = {
  args: {
    screen: 'shell',
    workspaceId: STORY_PERSONAL_WS_ID,
    personalLocked: true,
    route: { kind: 'workspace', workspaceId: STORY_PERSONAL_WS_ID },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'own-space-locked');
  },
};

export const EmptyWorkspace: Story = {
  args: {
    screen: 'shell',
    workspaceId: STORY_TEAM_WS_ID,
    emptyWorkspace: true,
    route: { kind: 'workspace', workspaceId: STORY_TEAM_WS_ID },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'workspace-start');
  },
};

export const NotFound404: Story = {
  args: {
    screen: 'shell',
    workspaceId: STORY_TEAM_WS_ID,
    route: { kind: 'unknown' },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'not-found');
  },
};

export const OrganizationAdmin: Story = {
  args: { screen: 'org-admin' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'org-page');
    await waitForSelector(canvasElement, '#org-sec-workspaces');
    await waitForTestId(canvasElement, 'org-records');
  },
};

export const OperatorAdmin: Story = {
  args: { screen: 'operator-admin' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'operator-admin-page');
    await waitForTestId(canvasElement, 'operator-overview-tab');
  },
};

export const MigrationHub: Story = {
  args: {
    screen: 'shell',
    workspaceId: STORY_TEAM_WS_ID,
    route: { kind: 'migrate', workspaceId: STORY_TEAM_WS_ID },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'migration-hub-page');
    await waitForTestId(canvasElement, 'migration-dropzone');
  },
};

export const DocumentStudio: Story = {
  args: {
    screen: 'shell',
    workspaceId: STORY_TEAM_WS_ID,
    route: {
      kind: 'studio',
      workspaceId: STORY_TEAM_WS_ID,
      containerId: STORY_WIKI_ID,
      fileId: STORY_STUDIO_FILE_ID,
    },
  },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'document-studio');
    await waitForTestId(canvasElement, 'studio-text-field');
  },
};

export const PublicSite: Story = {
  args: { screen: 'public-site' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'public-site');
    await waitForTestId(canvasElement, 'site-title');
    await waitForTestId(canvasElement, 'site-article');
    await waitForTestId(canvasElement, 'site-page-title');
  },
};

export const IntakeForm: Story = {
  args: { screen: 'intake-form' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'intake-page');
    await waitForSelector(canvasElement, 'form');
  },
};

export const BookingPage: Story = {
  args: { screen: 'booking-page' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'booking-page');
    await waitForTestId(canvasElement, 'booking-slot');
  },
};

export const SharedWiki: Story = {
  args: { screen: 'shared-wiki' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'shared-board');
    await waitForTestId(canvasElement, 'shared-title');
    await waitForTestId(canvasElement, 'shared-wiki');
    await waitForTestId(canvasElement, 'page-body');
  },
};

export const SharedJournal: Story = {
  args: { screen: 'shared-journal' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'shared-board');
    await waitForTestId(canvasElement, 'shared-title');
    await waitForTestId(canvasElement, 'shared-journal-page');
    await waitForTestId(canvasElement, 'shared-journal-entry');
  },
};

export const SharedTrip: Story = {
  args: { screen: 'shared-trip' },
  play: async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    await waitForTestId(canvasElement, 'shared-board');
    await waitForTestId(canvasElement, 'shared-title');
    await waitForTestId(canvasElement, 'shared-trip');
    await waitForTestId(canvasElement, 'trip-screen');
  },
};
