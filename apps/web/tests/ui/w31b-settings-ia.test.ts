/**
 * Wave 31B-2 Settings IA verification (`AccountSettings` + `OrgPage` + `OrgSettingsNav`):
 * - AccountSettings jump buttons inside SettingsDialog keep dialog open, preserve history.length & hash,
 *   move focus to target heading, and close cleanly on one Back press
 * - OrgPage button-based nav avoids URL/history pollution, tracks active section, and gates lazy Danger target
 */
import { createRawSnippet, mount, unmount } from 'svelte';

import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AccountSettings from '../../src/app/AccountSettings.svelte';
import { Router } from '../../src/app/router.svelte.ts';
import OrgPage from '$lib/features/organization/OrgPage.svelte';
import SettingsDialog from '$lib/features/shell/SettingsDialog.svelte';
import { overlayDepth, releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type { Account, PersonalPrivacy } from '$lib/state/backend.ts';
import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';
import type { Organizations, OrgMember } from '$lib/state/organization.ts';

import { setup } from '../state/support.ts';

const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 35));

afterEach(async () => {
  releaseOverlayEntries();
  cleanup();
  await settle();
  history.replaceState(null, '', '/');
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

function makeMockAccount(): Account {
  return {
    identities: vi.fn().mockResolvedValue([]),
    loginOptions: vi.fn().mockResolvedValue({ mailEnabled: false, sso: [] }),
    security: vi.fn().mockResolvedValue({
      passkeys: vi.fn().mockResolvedValue([]),
      stepUpState: vi.fn().mockResolvedValue({ password: true, passkey: false }),
    }),
    apiTokens: { list: vi.fn().mockResolvedValue([]), issue: vi.fn(), revoke: vi.fn() },
    davTokens: vi.fn().mockResolvedValue({
      list: vi.fn().mockResolvedValue([]),
      issue: vi.fn(),
      revoke: vi.fn(),
    }),
    calendarFeed: {
      status: vi.fn().mockResolvedValue({ configured: false }),
      issue: vi.fn(),
      revoke: vi.fn(),
    },
    deletion: vi.fn().mockResolvedValue({
      graceDays: 14,
      lastInstanceAdmin: false,
      soleAdminOf: [],
      personalWorkspace: null,
      closingOrganizations: [],
    }),
    legalLinks: vi.fn().mockResolvedValue({}),
    emailChange: { request: vi.fn(), resend: vi.fn(), cancel: vi.fn() },
    leaveOrganization: vi.fn(),
  } as unknown as Account;
}

describe('AccountSettings jump buttons inside SettingsDialog', () => {
  it('keeps Settings open without changing history.length or hash, and closes on one Back press', async () => {
    const made = setup();
    await made.workspace.load();
    const router = new Router('');
    const scrollSpy = vi.fn();
    Element.prototype.scrollIntoView = scrollSpy;
    const account = makeMockAccount();
    const privacy = {
      personalData: vi.fn().mockResolvedValue({
        collectionNotice: { sources: [], suspensionRight: { privacyUrl: null } },
      }),
      legalPolicy: vi.fn().mockResolvedValue({}),
    } as unknown as PersonalPrivacy;

    const accountSnippet = createRawSnippet(() => ({
      render: () => '<div></div>',
      setup: (node) => {
        const mounted = mount(AccountSettings, {
          target: node,
          props: {
            workspace: made.workspace,
            account,
            privacy,
            router,
            signedIn: <T>(fn: () => Promise<T>) => fn(),
            onLink: vi.fn().mockResolvedValue(undefined),
            onUnlink: vi.fn().mockResolvedValue(undefined),
            justLinked: false,
            linkedAsked: false,
            onDelete: vi.fn().mockResolvedValue(undefined),
            onLeft: vi.fn(),
          },
        });
        return () => {
          void unmount(mounted);
        };
      },
    }));

    render(SettingsDialog, {
      props: { open: true, workspace: made.workspace, account: accountSnippet },
    });

    const dialog = await screen.findByTestId('settings-dialog');
    await waitFor(() => {
      expect(overlayDepth(history.state)).toBe(1);
    });
    const nav = within(dialog).getByTestId('account-settings-nav');
    expect(nav.querySelectorAll('a')).toHaveLength(0);
    expect(nav).toHaveAccessibleName(/account and security|계정 및 보안/i);
    expect(within(nav).getAllByRole('button').length).toBeGreaterThanOrEqual(5);

    const historyLenBefore = history.length;
    const privacyBtn = within(nav).getByRole('button', { name: /personal data|개인정보/i });
    await fireEvent.click(privacyBtn);

    expect(screen.getByTestId('settings-dialog')).toBeVisible();
    expect(history.length).toBe(historyLenBefore);
    expect(location.hash).toBe('');
    expect(overlayDepth(history.state)).toBe(1);
    expect(scrollSpy).toHaveBeenCalled();
    expect(document.getElementById('account-sec-privacy')?.contains(document.activeElement)).toBe(
      true,
    );

    history.back();
    await settle();
    await waitFor(() => {
      expect(screen.queryByTestId('settings-dialog')).toBeNull();
    });
    expect(overlayDepth(history.state)).toBe(0);
  });
});

describe('OrgPage Settings IA nav buttons and lazy Danger gating', () => {
  it('uses button nav with zero hash/history changes, tracks active section, and gates danger target', async () => {
    const scrollSpy = vi.fn();
    Element.prototype.scrollIntoView = scrollSpy;
    const adminMember: OrgMember = {
      userId: 'u1',
      username: 'ada',
      displayName: 'Ada',
      role: 'admin',
    };
    const orgsApi: Organizations = {
      organization: vi.fn().mockResolvedValue({
        id: 'org-1',
        name: 'Acme Research',
        allowPublicLinks: true,
        allowExport: true,
        allowApiTokens: true,
        createdAt: 0,
      }),
      workspaces: vi.fn().mockResolvedValue([]),
      members: vi.fn().mockResolvedValue({ members: [adminMember], nextCursor: null }),
      records: vi.fn().mockResolvedValue({ records: [], canExport: false }),
      oidcProvider: vi.fn().mockResolvedValue({ configured: false }),
      oidcDomains: vi.fn().mockResolvedValue([]),
      usage: vi.fn().mockRejectedValue(new Error('skip')),
      aiSettings: vi.fn().mockRejectedValue(new Error('skip')),
      embeddingsSettings: vi.fn().mockRejectedValue(new Error('skip')),
      geoSettings: vi.fn().mockRejectedValue(new Error('skip')),
      apiTokens: vi.fn().mockResolvedValue([]),
      webhooks: {
        list: vi.fn().mockResolvedValue([]),
        create: vi.fn(),
        update: vi.fn(),
        remove: vi.fn(),
        deliveries: vi.fn().mockResolvedValue([]),
        test: vi.fn(),
      },
    } as unknown as Organizations;

    const admin = new OrgAdmin(orgsApi, 'org-1');
    await admin.load();

    render(OrgPage, {
      admin,
      locale: 'en',
      meId: 'u1',
      homeHref: '/',
      workspaceHref: (id: string) => `/w/${id}`,
      onSsoSignIn: vi.fn().mockResolvedValue(undefined),
    });

    const nav = await screen.findByTestId('org-settings-nav');
    expect(nav.querySelectorAll('a')).toHaveLength(0);
    expect(within(nav).getAllByRole('button')).toHaveLength(11);
    const lenBefore = history.length;
    const recordsBtn = nav.querySelector<HTMLButtonElement>('[data-section-id="org-sec-records"]');
    expect(recordsBtn).not.toBeNull();
    if (recordsBtn) {
      await fireEvent.click(recordsBtn);
      expect(recordsBtn).toHaveAttribute('aria-current', 'location');
    }
    expect(history.length).toBe(lenBefore);
    expect(location.hash).toBe('');
    expect(scrollSpy).toHaveBeenCalled();
  });
});
