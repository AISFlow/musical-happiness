/**
 * Deterministic zero-network stubs for `Account` and `People` so assembled
 * Storybook screens mount the authentic `WorkspaceShellHost` completely offline.
 */
import type { Account, AccountDeletion } from '$lib/state/backend.ts';
import type { People, WorkspaceMember } from '$lib/state/people-types.ts';
import type { Security } from '$lib/state/security.ts';
import type { MemoryBackend } from '$lib/state/memory/backend.ts';
import type { World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_ORG_ID,
  STORY_PERSONAL_WS_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  type StoryLocaleCode,
} from './ids.ts';

const DAY = 86_400_000;

export function createStoryAccount(
  world: World,
  backend: MemoryBackend,
  userId: string,
  locale: StoryLocaleCode,
): Account {
  const security: Security = {
    passkeys: () =>
      Promise.resolve([
        {
          id: 'passkey-story-1',
          label: bi(locale, 'Work Laptop Passkey', '업무용 노트북 패스키'),
          createdAt: STORY_NOW - 30 * DAY,
          lastUsedAt: STORY_NOW - DAY,
          transports: ['internal'],
          backedUp: true,
        },
      ]),
    addPasskey: (label) =>
      Promise.resolve({
        id: world.newId(),
        label,
        createdAt: STORY_NOW,
        transports: ['internal'],
        backedUp: true,
      }),
    renamePasskey: () => Promise.resolve(),
    removePasskey: () => Promise.resolve(),
    stepUpState: () =>
      Promise.resolve({
        password: true,
        passkey: true,
        steppedUpAt: STORY_NOW,
        method: 'password',
        windowMillis: 15 * 60_000,
      }),
    stepUpWithPasskey: () => Promise.resolve(),
    signInWithPasskey: () => Promise.resolve(),
    orgDeletion: (orgId) =>
      Promise.resolve({
        orgId,
        name: world.workspace.title,
        graceDays: 30,
        requirePasskey: false,
      }),
    scheduleOrgDeletion: (orgId, name) =>
      Promise.resolve({
        orgId,
        name,
        graceDays: 30,
        requirePasskey: false,
      }),
    cancelOrgDeletion: () => Promise.resolve(),
    orgPasskeyPolicy: () => Promise.resolve({ required: false, canRequire: true }),
    setOrgPasskeyPolicy: (_orgId, required) => Promise.resolve({ required, canRequire: true }),
  };

  const deletionInfo: AccountDeletion = {
    graceDays: 30,
    proof: 'password',
    lastInstanceAdmin: false,
    soleAdminOf: [],
    organizations: [
      {
        id: STORY_PERSONAL_WS_ID,
        kind: 'personal',
        name: '',
        boards: 0,
        wikis: 0,
        courses: 0,
        journals: 0,
        diaries: 1,
        files: 0,
      },
    ],
  };

  return {
    signIn: () => Promise.resolve(),
    signInWithPasskey: () => Promise.resolve(),
    security: () => Promise.resolve(security),
    orgDeletionsWaiting: () => Promise.resolve([]),
    register: () => Promise.resolve('made'),
    previewInvitation: () =>
      Promise.resolve({
        workspaceName: world.workspace.title,
        inviterName: bi(locale, 'Hana Kim', '김하나'),
        ssoRequired: false,
      }),
    acceptInvitation: () => Promise.resolve({ workspaceId: STORY_TEAM_WS_ID }),
    signOut: () => Promise.resolve(),
    changePassword: () => Promise.resolve(),
    setPassword: () => Promise.resolve(),
    loginOptions: () =>
      Promise.resolve({
        registrationOpen: true,
        mailEnabled: false,
        emailVerification: false,
        organizationRequired: false,
        signupValve: 'open',
        passkeys: true,
      }),
    legalLinks: () => Promise.resolve({}),
    legalPolicy: () => backend.privacy.legalPolicy(),
    personalData: () => backend.privacy.personalData(),
    reconsent: (request) => backend.privacy.reconsent(request),
    startOidc: () => Promise.resolve('https://example.invalid/oidc'),
    startOidcCarryOver: () => Promise.resolve('https://example.invalid/oidc'),
    finishHeldSignIn: () => Promise.resolve(),
    identities: () => Promise.resolve([]),
    unlinkIdentity: () => Promise.resolve(),
    deletion: () => Promise.resolve(deletionInfo),
    requestDeletion: () => Promise.resolve(STORY_NOW + 30 * DAY),
    leaveOrganization: () => Promise.resolve(),
    cancelDeletion: () => Promise.resolve(),
    emailChange: {
      request: () => Promise.resolve(),
      resend: () => Promise.resolve(),
      cancel: () => Promise.resolve(),
      confirm: () => Promise.resolve(),
      revert: () => Promise.resolve(undefined),
      completeEdu: () => Promise.resolve(),
    },
    apiTokens: {
      list: () => Promise.resolve([]),
      issue: (draft) =>
        Promise.resolve({
          token: 'fvoci_pat_story_placeholder',
          apiToken: {
            id: world.newId(),
            userId,
            name: draft.name,
            tokenPrefix: 'fvoci_pat_story1',
            scope: draft.scope,
            workspaces: [
              { workspaceId: STORY_TEAM_WS_ID, orgId: STORY_ORG_ID, name: world.workspace.title },
            ],
            allowPersonalSpace: draft.allowPersonalSpace,
            notifySelf: draft.notifySelf,
            createdAt: STORY_NOW,
            expiresAt: STORY_NOW + draft.expiresInDays * DAY,
          },
        }),
      revoke: () => Promise.resolve(),
    },
    davTokens: () =>
      Promise.resolve({
        list: () => Promise.resolve([]),
        issue: (draft) =>
          Promise.resolve({
            token: 'fvoci_dav_story_placeholder',
            davToken: {
              id: world.newId(),
              userId,
              orgId: STORY_ORG_ID,
              orgName: world.workspace.title,
              workspaceId: STORY_TEAM_WS_ID,
              workspaceName: world.workspace.title,
              name: draft.name,
              tokenPrefix: 'fvoci_dav_story1',
              scopes: draft.scopes,
              access: draft.access ?? 'read_write',
              createdAt: STORY_NOW,
            },
          }),
        revoke: () => Promise.resolve(),
      }),
    calendarFeed: {
      status: () => Promise.resolve({ active: false }),
      issue: () =>
        Promise.resolve({
          active: true,
          createdAt: STORY_NOW,
          httpsUrl: 'https://example.invalid/feed.ics',
          webcalUrl: 'webcal://example.invalid/feed.ics',
        }),
      revoke: () => Promise.resolve(),
    },
  };
}

export function createStoryPeople(world: World): People {
  const members = (): WorkspaceMember[] =>
    [...world.users.values()].map((user, index) => ({
      userId: user.id,
      username: user.username,
      displayName: user.displayName,
      role: index === 0 ? 'admin' : 'member',
      assignableRoles: ['admin', 'member', 'guest'],
    }));
  let guestsAllowed = true;
  return {
    members: () => Promise.resolve(members()),
    setRole: (_workspaceId, targetUserId, role) => {
      const found = members().find((member) => member.userId === targetUserId) ?? members()[0];
      if (!found) return Promise.reject(new Error('no workspace members'));
      return Promise.resolve({ ...found, role });
    },
    removeMember: () => Promise.resolve(),
    invitations: () => Promise.resolve([]),
    inviteMembers: () =>
      Promise.resolve({
        id: world.newId(),
        role: 'member',
        createdBy: STORY_READER_ID,
        createdAt: STORY_NOW,
        expiresAt: STORY_NOW + 7 * DAY,
        uses: 0,
        token: 'story-invite-member',
      }),
    inviteGuest: (_workspaceId, containerId) =>
      Promise.resolve({
        id: world.newId(),
        role: 'guest',
        containerId,
        createdBy: STORY_READER_ID,
        createdAt: STORY_NOW,
        expiresAt: STORY_NOW + 7 * DAY,
        uses: 0,
        token: 'story-invite-guest',
      }),
    revokeInvitation: () => Promise.resolve(),
    guestInvitations: () => Promise.resolve(guestsAllowed),
    setGuestInvitations: (_workspaceId, enabled) => {
      guestsAllowed = enabled;
      return Promise.resolve(guestsAllowed);
    },
  };
}
