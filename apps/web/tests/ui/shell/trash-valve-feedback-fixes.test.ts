/**
 * Regression tests for Wave 27A R1 frontend findings:
 * - F-05: WaitlistPanel rendered outside outer SignInPage `<form>` (zero nested forms)
 * - F-12: GrowthTab load error + retry, pagination, required audit reason, inline confirmation
 * - F-13: FeedbackDialog mobile scroll classes and Close button form reset
 * - F-17: PersonalPrivacySection accurate step-up error mapping (400 vs 429 vs 500)
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PersonalPrivacySection from '$lib/features/account/PersonalPrivacySection.svelte';
import SignInPage from '$lib/features/account/SignInPage.svelte';
import GrowthTab from '$lib/features/operator-admin/GrowthTab.svelte';
import FeedbackDialog from '$lib/features/shell/FeedbackDialog.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  BackendError,
  type CollectionNotice,
  type OperatorAdminApi,
  type PersonalDataPackage,
  type User,
} from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe('F-05: SignInPage renders WaitlistPanel outside outer <form>', () => {
  it('mounts waitlist-form without any ancestor <form>', async () => {
    render(SignInPage, {
      props: {
        onSignIn: vi.fn(() => Promise.resolve()),
        onRegister: vi.fn(() => Promise.resolve('made' as const)),
        optionsOf: vi.fn(() =>
          Promise.resolve({ registrationOpen: false, signupValve: 'waitlist' as const }),
        ),
        onJoinWaitlist: vi.fn(() => Promise.resolve()),
      },
    });
    const openBtn = await screen.findByTestId('waitlist-open');
    await fireEvent.click(openBtn);
    const waitlistForm = await screen.findByTestId('waitlist-form');
    expect(waitlistForm.tagName).toBe('FORM');
    expect(waitlistForm.parentElement?.closest('form')).toBeNull();
  });
});

describe('F-12: Operator GrowthTab error handling, pagination, reason, and confirmation', () => {
  function makeApi(overrides: Partial<OperatorAdminApi> = {}): OperatorAdminApi {
    return {
      overview: vi.fn(() =>
        Promise.resolve({
          activeUserCount: 1,
          suspendedUserCount: 0,
          pendingDeletionUserCount: 0,
          sharedOrganizationCount: 0,
          uninspectedAuditCount: 0,
          termsVersion: '1',
          privacyVersion: '1',
          signupValve: 'waitlist' as const,
          waitlistCount: 2,
        }),
      ),
      listAudit: vi.fn(() => Promise.resolve({ entries: [], nextBefore: null })),
      inspectAudit: vi.fn(() => Promise.resolve({ inspectedCount: 0, inspectedAt: 1000 })),
      listPrivileges: vi.fn(() => Promise.resolve({ entries: [], nextBefore: null })),
      listDestructions: vi.fn(() => Promise.resolve({ entries: [], nextBefore: null })),
      searchUsers: vi.fn(() => Promise.resolve({ users: [] })),
      setSuspension: vi.fn(() => Promise.resolve({ userId: 'u-1', processingSuspendedAt: null })),
      verifyEmail: vi.fn(() => Promise.resolve()),
      eraseUser: vi.fn(() => Promise.resolve()),
      releaseOrgSso: vi.fn(() => Promise.resolve()),
      personalDataPackage: vi.fn(() => Promise.reject(new Error('unused'))),
      updatePolicies: vi.fn(() => Promise.resolve({ termsVersion: '1', privacyVersion: '1' })),
      listMailSuppressions: vi.fn(() => Promise.resolve({ entries: [], nextBefore: null })),
      lookupMailSuppression: vi.fn(() =>
        Promise.resolve({ addressRef: 'hmac-sha256:00', suppression: null, softBounces: 0 }),
      ),
      suppressMailAddress: vi.fn(() => Promise.reject(new Error('unused'))),
      liftMailSuppression: vi.fn(() => Promise.reject(new Error('unused'))),
      orgEntitlements: vi.fn(() => Promise.reject(new Error('unused'))),
      grantOrgEntitlements: vi.fn(() => Promise.reject(new Error('unused'))),
      orgSecretModules: vi.fn(() => Promise.reject(new Error('unused'))),
      setOrgSecretModules: vi.fn(() => Promise.reject(new Error('unused'))),
      productStats: vi.fn(() => Promise.resolve({ days: 30, suppressionThreshold: 5, rows: [] })),
      updateSignupValve: vi.fn(() => Promise.resolve({ valve: 'waitlist' as const })),
      listWaitlist: vi.fn(() =>
        Promise.resolve({
          entries: [
            {
              id: 'wl-1',
              email: 'first@example.edu',
              note: 'Lab A',
              language: 'en',
              pipaConsentedAt: 1000,
              createdAt: 1000,
            },
          ],
          total: 2,
          nextBefore: 'wl-1',
        }),
      ),
      eraseWaitlistEntry: vi.fn(() => Promise.resolve()),
      listFeedback: vi.fn(() =>
        Promise.resolve({
          entries: [
            {
              id: 'fb-1',
              category: 'bug' as const,
              summary: 'First bug',
              message: 'Details 1',
              contactEmail: '',
              createdAt: 1000,
            },
          ],
          nextBefore: 'fb-1',
        }),
      ),
      deleteFeedbackEntry: vi.fn(() => Promise.resolve()),
      ...overrides,
    };
  }

  it('shows error + retry instead of false empty state when growth load fails', async () => {
    const listWaitlist = vi
      .fn()
      .mockRejectedValueOnce(new BackendError(500, { detail: 'db down' }))
      .mockResolvedValueOnce({ entries: [], total: 0, nextBefore: null });
    const store = new OperatorAdminStore(makeApi({ listWaitlist }));
    await store.growth.load();

    render(GrowthTab, { props: { store, locale: 'en', timeZone: 'UTC' } });
    expect(screen.getByTestId('operator-growth-error')).toBeInTheDocument();
    expect(screen.queryByTestId('operator-waitlist-empty')).not.toBeInTheDocument();

    await fireEvent.click(screen.getByTestId('operator-growth-retry'));
    await waitFor(() => {
      expect(screen.queryByTestId('operator-growth-error')).not.toBeInTheDocument();
    });
    expect(screen.getByTestId('operator-waitlist-empty')).toBeInTheDocument();
  });

  it('paginates waitlist & feedback, requires audit reason, and confirms irreversible erasure', async () => {
    const listWaitlist = vi
      .fn()
      .mockResolvedValueOnce({
        entries: [
          {
            id: 'wl-1',
            email: 'first@example.edu',
            note: '',
            language: 'en',
            pipaConsentedAt: 1000,
            createdAt: 1000,
          },
        ],
        total: 2,
        nextBefore: 'wl-1',
      })
      .mockResolvedValueOnce({
        entries: [
          {
            id: 'wl-2',
            email: 'second@example.edu',
            note: '',
            language: 'en',
            pipaConsentedAt: 900,
            createdAt: 900,
          },
        ],
        total: 2,
        nextBefore: null,
      });
    const eraseWaitlistEntry = vi
      .fn()
      .mockRejectedValueOnce(new BackendError(500, { detail: 'erase failed' }))
      .mockResolvedValueOnce(undefined);
    const store = new OperatorAdminStore(makeApi({ listWaitlist, eraseWaitlistEntry }));
    await store.growth.load();

    render(GrowthTab, { props: { store, locale: 'en', timeZone: 'UTC' } });
    await fireEvent.click(screen.getByTestId('operator-waitlist-more'));
    await waitFor(() => {
      expect(screen.getByText('second@example.edu')).toBeInTheDocument();
    });

    // Clicking Erase opens inline confirmation without immediately calling the API.
    const eraseButtons = screen.getAllByTestId('operator-waitlist-erase');
    const firstErase = eraseButtons[0];
    if (!firstErase) throw new Error('expected erase button');
    await fireEvent.click(firstErase);
    expect(eraseWaitlistEntry).not.toHaveBeenCalled();

    // Confirming with blank reason shows required-reason error and refuses to fabricate a reason.
    await fireEvent.click(screen.getByTestId('operator-waitlist-erase-confirm'));
    expect(screen.getByTestId('operator-growth-action-error')).toHaveTextContent(
      m.operator_reason_required(),
    );
    expect(eraseWaitlistEntry).not.toHaveBeenCalled();

    // Entering reason and confirming catches backend error cleanly, then succeeds on retry.
    await fireEvent.input(screen.getByTestId('operator-growth-action-reason'), {
      target: { value: 'PIPA subject request' },
    });
    await fireEvent.click(screen.getByTestId('operator-waitlist-erase-confirm'));
    await waitFor(() => {
      expect(screen.getByTestId('operator-growth-action-error')).toBeInTheDocument();
    });
    expect(eraseWaitlistEntry).toHaveBeenCalledWith('wl-1', 'PIPA subject request');

    await fireEvent.click(screen.getByTestId('operator-waitlist-erase-confirm'));
    await waitFor(() => {
      expect(screen.queryByText('first@example.edu')).not.toBeInTheDocument();
    });
  });
});

describe('F-13: FeedbackDialog mobile scroll container and Close button reset', () => {
  it('applies mobile viewport scroll classes and clears stale sent state on Close', async () => {
    const { world, readerId } = seedWorld(await loadTemplates());
    const backend = new MemoryBackend(world, readerId);
    backend.submitFeedback = vi.fn(() => Promise.resolve({ id: 'fb-1', createdAt: Date.now() }));
    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load();

    const { rerender } = render(FeedbackDialog, { props: { open: true, workspace } });
    const dialog = screen.getByTestId('feedback-dialog');
    expect(dialog.className).toContain('overflow-y-auto');
    expect(dialog.className).toContain('overscroll-contain');
    expect(dialog.className).toContain(
      'max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))]',
    );

    await fireEvent.input(screen.getByTestId('feedback-summary'), { target: { value: 'Summary' } });
    await fireEvent.input(screen.getByTestId('feedback-message'), { target: { value: 'Details' } });
    await fireEvent.click(screen.getByTestId('feedback-submit'));
    await screen.findByTestId('feedback-sent');

    const footerClose = within(screen.getByTestId('feedback-form')).getByRole('button', {
      name: m.ui_close(),
    });
    await fireEvent.click(footerClose);
    await rerender({ open: true, workspace });
    expect(screen.queryByTestId('feedback-sent')).not.toBeInTheDocument();
  });
});

describe('F-17: PersonalPrivacySection confirmPassword error mapping', () => {
  const me: User = {
    id: '01930000-0000-7000-8000-000000000010',
    username: 'hana',
    email: 'hana@example.test',
    displayName: 'Hana',
    isAdmin: false,
    hasPassword: true,
    createdAt: 1000,
    updatedAt: 1000,
  };
  const notice: CollectionNotice = {
    sources: [{ kind: 'direct', firstAt: 1000 }],
    suspensionRight: { law: 'pipa_article_37', privacyUrl: null, suspendedAt: null },
  };

  it('distinguishes invalid_credentials, 429 rate limits, and generic export failures', async () => {
    const confirmPassword = vi
      .fn()
      .mockRejectedValueOnce(
        new BackendError(400, { detail: 'bad', reason: 'invalid_credentials' }),
      )
      .mockRejectedValueOnce(new BackendError(429, { detail: 'slow down' }))
      .mockRejectedValueOnce(new BackendError(500, { detail: 'server error' }));

    render(PersonalPrivacySection, {
      props: {
        me,
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalData: vi.fn<() => Promise<PersonalDataPackage>>(() =>
          Promise.reject(new Error('unused')),
        ),
        exportPersonalArchive: vi.fn(() =>
          Promise.reject(
            new BackendError(403, { detail: 'step up', reason: 'password_confirmation_required' }),
          ),
        ),
        confirmPassword,
        readCollectionNotice: vi.fn(() => Promise.resolve(notice)),
      },
    });

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    const form = await screen.findByTestId('export-archive-step-up');
    const pwdInput = form.querySelector<HTMLInputElement>('input[type="password"]');
    if (!pwdInput) throw new Error('expected password input');

    await fireEvent.input(pwdInput, { target: { value: 'wrong-pass' } });
    await fireEvent.submit(form);
    await waitFor(() => {
      expect(screen.getByTestId('export-personal-data-problem')).toHaveTextContent(
        m.account_invalid_credentials(),
      );
    });

    await fireEvent.submit(form);
    await waitFor(() => {
      expect(screen.getByTestId('export-personal-data-problem')).toHaveTextContent(
        m.account_rate_limited(),
      );
    });

    await fireEvent.submit(form);
    await waitFor(() => {
      expect(screen.getByTestId('export-personal-data-problem')).toHaveTextContent(
        m.account_privacy_export_failed(),
      );
    });
  });
});
