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
import PasswordNoticeHost from '../../src/app/PasswordNoticeHost.svelte';
import { Router } from '../../src/app/router.svelte.ts';
import LinkedSignIns from '$lib/features/account/LinkedSignIns.svelte';
import OrgPage from '$lib/features/organization/OrgPage.svelte';
import SettingsDialog from '$lib/features/shell/SettingsDialog.svelte';
import { overlayDepth, releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type { Account, PersonalPrivacy } from '$lib/state/backend.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';
import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';
import type { Organizations, OrgMember } from '$lib/state/organization.ts';
import type { Security } from '$lib/state/security.ts';

import { setup } from '../state/support.ts';

const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 35));
const originalScrollIntoView = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollIntoView');

function restoreScrollIntoView(): void {
  if (originalScrollIntoView) {
    Object.defineProperty(Element.prototype, 'scrollIntoView', originalScrollIntoView);
  } else {
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  }
}

afterEach(async () => {
  releaseOverlayEntries();
  cleanup();
  await settle();
  restoreScrollIntoView();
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

  it('opens Settings directly to the expanded email-change input when clicked from EmailNotice', async () => {
    const made = setup();
    const { world, backend, workspace } = made;
    const reader = world.users.get(backend.userId);
    if (!reader) throw new Error('no reader');
    world.users.set(reader.id, { ...reader, hasPassword: true, email: 'ada@work.example' });
    const personal = (await backend.workspaces()).find((one) => one.kind === 'personal');
    if (!personal) throw new Error('no personal workspace');
    await backend.createBoard(personal.id, { title: 'Mine' }, firstKanban([], 'Board'));
    await workspace.load(personal.id);

    const router = new Router('');
    const scrollSpy = vi.fn();
    const originalScrollIntoView = Object.getOwnPropertyDescriptor(
      Element.prototype,
      'scrollIntoView',
    );
    Element.prototype.scrollIntoView = scrollSpy;
    const account = makeMockAccount();
    (account.loginOptions as ReturnType<typeof vi.fn>).mockResolvedValue({
      mailEnabled: true,
      sso: [],
    });
    const privacy = {
      personalData: vi.fn().mockResolvedValue({
        collectionNotice: { sources: [], suspensionRight: { privacyUrl: null } },
      }),
      legalPolicy: vi.fn().mockResolvedValue({}),
    } as unknown as PersonalPrivacy;

    let unmountSettings: (() => void) | undefined;
    const accountSnippet = createRawSnippet(() => ({
      render: () => '<div></div>',
      setup: (node) => {
        const mounted = mount(AccountSettings, {
          target: node,
          props: {
            workspace,
            account,
            privacy,
            router,
            signedIn: <T>(fn: () => Promise<T>) => fn(),
            onLink: vi.fn().mockResolvedValue(undefined),
            onUnlink: vi.fn().mockResolvedValue(undefined),
            justLinked: false,
            emailAsked: true,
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

    try {
      render(PasswordNoticeHost, {
        props: {
          workspace,
          account,
          onProvider: vi.fn(),
          onOpenEmailSettings: () => {
            const rendered = render(SettingsDialog, {
              props: { open: true, workspace, account: accountSnippet },
            });
            unmountSettings = () => {
              rendered.unmount();
            };
          },
        },
      });

      const openEmail = await screen.findByTestId('email-notice-settings');
      await fireEvent.click(openEmail);

      expect(screen.queryByTestId('email-notice')).toBeNull();
      const dialog = await screen.findByTestId('settings-dialog');
      const emailSection = within(dialog).getByTestId('email-change');
      await waitFor(() => {
        expect(within(emailSection).getByLabelText('New email address')).toHaveFocus();
      });
      expect(scrollSpy).toHaveBeenCalledWith({ block: 'start' });
    } finally {
      unmountSettings?.();
      if (originalScrollIntoView) {
        Object.defineProperty(Element.prototype, 'scrollIntoView', originalScrollIntoView);
      } else {
        Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
      }
    }
  });

  it('keeps a single unique status region in LinkedSignIns while identities load after OIDC link', () => {
    render(LinkedSignIns, {
      props: {
        read: () => new Promise(() => undefined),
        organizations: () => new Promise(() => undefined),
        onLink: vi.fn().mockResolvedValue(undefined),
        onUnlink: vi.fn().mockResolvedValue(undefined),
        justLinked: true,
      },
    });
    const section = screen.getByTestId('linked-sign-ins');
    expect(within(section).getAllByRole('status')).toHaveLength(1);
    expect(within(section).getByRole('status')).toHaveTextContent(/connected/i);
  });
});

function makeOrgAdmin(): OrgAdmin {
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
  return new OrgAdmin(orgsApi, 'org-1');
}

function makeMockSecurity(): () => Promise<Security> {
  const security = {
    orgDeletion: vi.fn().mockResolvedValue({ name: 'Acme Research', graceDays: 14, refusal: null }),
    orgPasskeyPolicy: vi.fn().mockResolvedValue({ required: false, canRequire: true }),
    setOrgPasskeyPolicy: vi.fn().mockResolvedValue({ required: true, canRequire: true }),
    scheduleOrgDeletion: vi.fn().mockResolvedValue(undefined),
    stepUpState: vi.fn().mockResolvedValue({ password: true, passkey: false }),
    stepUpWithPasskey: vi.fn().mockResolvedValue(undefined),
  } as unknown as Security;
  return vi.fn<() => Promise<Security>>().mockResolvedValue(security);
}

interface ObserverRecord {
  callback: IntersectionObserverCallback;
  elements: Set<Element>;
  disconnected: boolean;
}

function stubIntersectionObserver(): ObserverRecord[] {
  const observers: ObserverRecord[] = [];
  class MockIntersectionObserver implements IntersectionObserver {
    readonly root = null;
    readonly rootMargin = '';
    readonly scrollMargin = '';
    readonly thresholds = [0];
    readonly #record: ObserverRecord;

    constructor(callback: IntersectionObserverCallback) {
      this.#record = { callback, elements: new Set(), disconnected: false };
      observers.push(this.#record);
    }

    observe(target: Element): void {
      this.#record.elements.add(target);
    }

    unobserve(target: Element): void {
      this.#record.elements.delete(target);
    }

    disconnect(): void {
      this.#record.disconnected = true;
      this.#record.elements.clear();
    }

    takeRecords(): IntersectionObserverEntry[] {
      return [];
    }
  }
  vi.stubGlobal('IntersectionObserver', MockIntersectionObserver);
  return observers;
}

describe('OrgPage Settings IA nav buttons, lazy Danger gating, and IntersectionObserver tracking', () => {
  it('gates Danger nav on both lazy chunk readiness and security prop, tracks observer entries, and keeps Danger active on click', async () => {
    const scrollSpy = vi.fn();
    const originalScrollIntoView = Object.getOwnPropertyDescriptor(
      Element.prototype,
      'scrollIntoView',
    );
    Element.prototype.scrollIntoView = scrollSpy;
    try {
      const observers = stubIntersectionObserver();

      const admin = makeOrgAdmin();
      await admin.load();
      const security = makeMockSecurity();

      render(OrgPage, {
        admin,
        locale: 'en',
        meId: 'u1',
        homeHref: '/',
        workspaceHref: (id: string) => `/w/${id}`,
        onSsoSignIn: vi.fn().mockResolvedValue(undefined),
        security,
      });

      const nav = screen.getByTestId('org-settings-nav');
      expect(nav.querySelectorAll('a')).toHaveLength(0);
      // Before the lazy OrgDangerZone chunk finishes loading, neither the section nor the nav item exists.
      expect(document.getElementById('org-sec-danger')).toBeNull();
      expect(nav.querySelector('[data-section-id="org-sec-danger"]')).toBeNull();
      expect(within(nav).getAllByRole('button')).toHaveLength(11);

      // Once the lazy chunk resolves with security configured, both section and nav button mount.
      await waitFor(() => {
        expect(nav.querySelector('[data-section-id="org-sec-danger"]')).not.toBeNull();
        expect(document.getElementById('org-sec-danger')).not.toBeNull();
      });
      expect(within(nav).getAllByRole('button')).toHaveLength(12);

      const activeObserver = observers[observers.length - 1];
      expect(activeObserver).toBeDefined();
      const aiSection = document.getElementById('org-sec-ai');
      const recordsSection = document.getElementById('org-sec-records');
      const dangerSection = document.getElementById('org-sec-danger');
      if (!activeObserver || !aiSection || !recordsSection || !dangerSection) {
        throw new Error('missing observed organization sections');
      }

      // Observer entry updates aria-current="location" cleanly on scroll.
      activeObserver.callback(
        [{ target: aiSection, isIntersecting: true } as unknown as IntersectionObserverEntry],
        {} as IntersectionObserver,
      );
      await waitFor(() => {
        expect(nav.querySelector('[data-section-id="org-sec-ai"]')).toHaveAttribute(
          'aria-current',
          'location',
        );
      });

      // Clicking a short last section (Danger Zone) keeps aria-current="location" even when
      // the observer reports an earlier section intersecting the top band while scroll settles.
      const lenBefore = history.length;
      const dangerBtn = nav.querySelector<HTMLButtonElement>('[data-section-id="org-sec-danger"]');
      expect(dangerBtn).not.toBeNull();
      if (dangerBtn) {
        await fireEvent.click(dangerBtn);
        expect(dangerBtn).toHaveAttribute('aria-current', 'location');
      }
      expect(history.length).toBe(lenBefore);
      expect(location.hash).toBe('');
      expect(scrollSpy).toHaveBeenCalled();

      activeObserver.callback(
        [
          { target: aiSection, isIntersecting: false } as unknown as IntersectionObserverEntry,
          { target: recordsSection, isIntersecting: true } as unknown as IntersectionObserverEntry,
          { target: dangerSection, isIntersecting: false } as unknown as IntersectionObserverEntry,
        ],
        {} as IntersectionObserver,
      );
      expect(nav.querySelector('[data-section-id="org-sec-danger"]')).toHaveAttribute(
        'aria-current',
        'location',
      );
      expect(nav.querySelector('[data-section-id="org-sec-records"]')).not.toHaveAttribute(
        'aria-current',
      );

      // Without security (even after dangerChunk is loaded in module cache), Danger nav is omitted.
      cleanup();
      render(OrgPage, {
        admin,
        locale: 'en',
        meId: 'u1',
        homeHref: '/',
        workspaceHref: (id: string) => `/w/${id}`,
        onSsoSignIn: vi.fn().mockResolvedValue(undefined),
      });
      const navNoSecurity = await screen.findByTestId('org-settings-nav');
      expect(within(navNoSecurity).getAllByRole('button')).toHaveLength(11);
      expect(navNoSecurity.querySelector('[data-section-id="org-sec-danger"]')).toBeNull();
      expect(document.getElementById('org-sec-danger')).toBeNull();
    } finally {
      if (originalScrollIntoView) {
        Object.defineProperty(Element.prototype, 'scrollIntoView', originalScrollIntoView);
      } else {
        Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
      }
    }
  });
});
