import type { Meta, StoryObj } from '@storybook/svelte';

import { forgetDraft } from '$lib/features/forms/intake-draft.ts';

import { fillForm, keepLengthGoal, openLength, takeSlotFromLondon } from './flow-steps.ts';
import {
  STORY_PERSONAL_WS_ID,
  STORY_STUDIO_FILE_ID,
  STORY_TEAM_WS_ID,
  STORY_WIKI_ID,
} from './ids.ts';
import OuterScreen from './OuterScreen.svelte';
import { STORY_FORM_TOKEN } from './outer-stubs.ts';
import { shows, waitForSelector } from './wait.ts';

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
  play: shows(['sign-in-form']),
};

export const VerifyEmail: Story = {
  args: { screen: 'verify-email' },
  play: shows(['verify-request-form']),
};

export const ConfirmEmail: Story = {
  args: { screen: 'confirm-email' },
  play: shows(['confirm-email', 'confirm-email-submit']),
};

export const PasswordForgot: Story = {
  args: { screen: 'password-forgot' },
  play: shows(['request-password-form']),
};

export const PasswordReset: Story = {
  args: { screen: 'password-reset' },
  play: shows(['reset-password-form']),
};

export const RevertEmail: Story = {
  args: { screen: 'revert-email' },
  play: shows(['revert-email', 'revert-email-submit']),
};

export const OwnSpaceLocked: Story = {
  args: {
    screen: 'shell',
    workspaceId: STORY_PERSONAL_WS_ID,
    personalLocked: true,
    route: { kind: 'workspace', workspaceId: STORY_PERSONAL_WS_ID },
  },
  play: shows(['own-space-locked']),
};

export const EmptyWorkspace: Story = {
  args: {
    screen: 'shell',
    workspaceId: STORY_TEAM_WS_ID,
    emptyWorkspace: true,
    route: { kind: 'workspace', workspaceId: STORY_TEAM_WS_ID },
  },
  play: shows(['workspace-start']),
};

export const NotFound404: Story = {
  args: {
    screen: 'shell',
    workspaceId: STORY_TEAM_WS_ID,
    route: { kind: 'unknown' },
  },
  play: shows(['not-found']),
};

export const OrganizationAdmin: Story = {
  args: { screen: 'org-admin' },
  play: shows(['org-page', '#org-sec-workspaces', 'org-records']),
};

export const OperatorAdmin: Story = {
  args: { screen: 'operator-admin' },
  play: shows(['operator-admin-page', 'operator-overview-tab']),
};

export const MigrationHub: Story = {
  args: {
    screen: 'shell',
    workspaceId: STORY_TEAM_WS_ID,
    route: { kind: 'migrate', workspaceId: STORY_TEAM_WS_ID },
  },
  play: shows(['migration-hub-page', 'migration-dropzone']),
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
    onReady: openLength,
  },
  beforeEach: keepLengthGoal,
  play: shows(['document-studio', 'studio-text-field', 'studio-stats-pages', 'studio-goal-bar']),
};

export const PublicSite: Story = {
  args: { screen: 'public-site' },
  play: shows(['public-site', 'site-title', 'site-article', 'site-page-title', 'site-reading']),
};

export const IntakeForm: Story = {
  args: { screen: 'intake-form' },
  beforeEach: () => () => {
    forgetDraft(STORY_FORM_TOKEN);
  },
  play: async (played) => {
    await shows(['intake-page', '[data-testid="intake-page"] form'])(played);
    await fillForm(played.canvasElement);
    await waitForSelector(played.canvasElement, '[role="progressbar"][aria-valuenow="2"]');
  },
};

export const BookingPage: Story = {
  args: { screen: 'booking-page' },
  play: async (played) => {
    await shows(['booking-page', 'booking-slot'])(played);
    await takeSlotFromLondon(played.canvasElement);
  },
};

export const SharedWiki: Story = {
  args: { screen: 'shared-wiki' },
  play: shows(['shared-board', 'shared-title', 'shared-wiki', 'page-body']),
};

export const SharedJournal: Story = {
  args: { screen: 'shared-journal' },
  play: shows(['shared-board', 'shared-title', 'shared-journal-page', 'shared-journal-entry']),
};

export const SharedTrip: Story = {
  args: { screen: 'shared-trip' },
  play: shows(['shared-board', 'shared-title', 'shared-trip', 'trip-screen']),
};
