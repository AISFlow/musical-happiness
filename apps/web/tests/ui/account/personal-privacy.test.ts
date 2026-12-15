/**
 * Component tests for data-subject personal privacy controls (`PersonalPrivacySection`)
 * and policy re-consent banner (`ReconsentBanner`).
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { signInChoices } from '../../../src/app/sign-in-organizations.ts';
import CollectionSources from '$lib/features/account/CollectionSources.svelte';
import {
  settingsPartAsked,
  withoutSettingsPartAsked,
} from '$lib/features/account/collection-sources.ts';
import PersonalPrivacySection from '$lib/features/account/PersonalPrivacySection.svelte';
import ReconsentBanner from '$lib/features/account/ReconsentBanner.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { LegalPolicy } from '$lib/logic/legal-links.ts';
import { emptyName } from '$lib/logic/person-names.ts';
import {
  BackendError,
  type CollectionNotice,
  type PersonalDataPackage,
  type SignInChoices,
  type User,
} from '$lib/state/backend.ts';

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
  vi.restoreAllMocks();
});

const SAMPLE_ME: User = {
  id: '01930000-0000-7000-8000-000000000010',
  username: 'hana',
  email: 'hana@example.test',
  displayName: '김하나',
  isAdmin: false,
  createdAt: Date.UTC(2026, 0, 15, 3, 0, 0),
  updatedAt: Date.UTC(2026, 3, 1, 0, 0, 0),
  termsVersion: '2026-01-01',
  termsAcceptedAt: Date.UTC(2026, 0, 15, 3, 0, 0),
  privacyVersion: '2026-01-01',
  privacyAcceptedAt: Date.UTC(2026, 0, 15, 3, 0, 0),
};

const SAMPLE_PACKAGE: PersonalDataPackage = {
  exportedAt: Date.UTC(2026, 3, 2, 1, 0, 0),
  account: {
    ...emptyName(),
    id: SAMPLE_ME.id,
    username: SAMPLE_ME.username,
    email: SAMPLE_ME.email,
    displayName: SAMPLE_ME.displayName,
    isAdmin: false,
    createdAt: Date.UTC(2026, 0, 15, 3, 0, 0),
    updatedAt: Date.UTC(2026, 3, 1, 0, 0, 0),
    termsVersion: '2026-01-01',
    privacyVersion: '2026-01-01',
  },
  identities: [],
  sessions: [],
  apiTokens: [],
  consents: [],
  organizations: [],
  workspaces: [],
  collectionNotice: {
    sources: [{ kind: 'direct', firstAt: Date.UTC(2026, 0, 15) }],
    suspensionRight: { law: 'pipa_article_37', privacyUrl: null, suspendedAt: null },
  },
};

/** An account invited by one organization, then tied to another's provider. */
const INVITED: CollectionNotice = {
  sources: [
    {
      kind: 'invitation',
      organization: '<b>Acme</b>',
      firstAt: Date.UTC(2026, 0, 10),
    },
    {
      kind: 'oidc',
      issuer: 'https://login.example.test/tenant',
      organization: null,
      firstAt: Date.UTC(2026, 1, 3),
    },
  ],
  suspensionRight: {
    law: 'pipa_article_37',
    privacyUrl: 'https://fvoci.example/privacy',
    suspendedAt: null,
  },
};

describe('PersonalPrivacySection', () => {
  it('displays accepted versions and the processing suspension warning, and builds no JSON file of its own', () => {
    render(PersonalPrivacySection, {
      props: {
        me: { ...SAMPLE_ME, processingSuspendedAt: Date.UTC(2026, 3, 1, 0, 0, 0) },
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalArchive: () => Promise.resolve(new Blob()),
        readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      },
    });

    expect(screen.getByTestId('processing-suspended-notice')).toHaveTextContent(
      'Personal data processing is suspended',
    );
    expect(screen.getByTestId('consent-terms-status')).toHaveTextContent('2026-01-01');
    expect(screen.getByTestId('consent-privacy-status')).toHaveTextContent('2026-01-01');
    // The profile's JSON is in the archive the server writes; the browser assembles none.
    expect(screen.queryByTestId('export-personal-data')).toBeNull();
    expect(screen.getAllByRole('button').map((button) => button.textContent.trim())).toEqual([
      'Download my data (.zip)',
    ]);
  });

  it('says what the archive holds beside its button, and nothing where there is none', () => {
    const props = {
      me: SAMPLE_ME,
      locale: 'en' as const,
      timeZone: 'UTC',
      readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
    };
    const archived = render(PersonalPrivacySection, {
      props: { ...props, exportPersonalArchive: () => Promise.resolve(new Blob()) },
    });
    const contents = screen.getByTestId('export-personal-archive-contents');
    expect(contents).toHaveTextContent(
      'What you wrote or made that is still in the Trash is included separately and marked as in the Trash.',
    );
    expect(contents).toHaveTextContent(
      'Other than the travelers and expenses others added to a trip you made and can still read, what others wrote is not included',
    );
    expect(contents).not.toHaveTextContent('nor are items in the Trash');
    expect(contents).toHaveTextContent(
      'Where you no longer can, only what you were the last to change is included, named by its identifier, without its title or settings.',
    );
    archived.unmount();

    render(PersonalPrivacySection, { props });
    expect(screen.queryByTestId('export-personal-archive-contents')).toBeNull();
  });

  it('describes the archive button by what the archive holds', () => {
    render(PersonalPrivacySection, {
      props: {
        me: SAMPLE_ME,
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalArchive: () => Promise.resolve(new Blob()),
        readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      },
    });
    expect(screen.getByTestId('export-personal-archive')).toHaveAccessibleDescription(
      /what others wrote is not included/,
    );
  });

  it('offers an archive that holds too much a space at a time, not again whole', async () => {
    vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:test');
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => undefined);
    const tooLong = new BackendError(503, { reason: 'personal_export_too_long' });
    const exportPersonalArchive = vi.fn((workspaceId?: string) =>
      workspaceId === 'ws-large' ? Promise.reject(tooLong) : Promise.resolve(new Blob()),
    );
    exportPersonalArchive.mockRejectedValueOnce(tooLong);
    render(PersonalPrivacySection, {
      props: {
        me: SAMPLE_ME,
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalArchive,
        archiveSpaces: [
          { id: 'ws-own', name: 'My space' },
          { id: 'ws-large', name: 'Lab' },
        ],
        readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      },
    });

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    const parts = await screen.findByTestId('export-archive-parts');
    expect(parts).toHaveTextContent('Download it one space at a time instead');
    expect(parts).not.toHaveTextContent(/try again/i);
    expect(screen.queryByTestId('export-personal-data-problem')).toBeNull();
    expect(screen.getByTestId('export-personal-archive')).toBeDisabled();
    const buttons = screen.getAllByTestId('export-archive-part');
    expect(buttons.map((button) => button.textContent.trim())).toEqual([
      'Download My space (.zip)',
      'Download Lab (.zip)',
    ]);

    await fireEvent.click(screen.getByRole('button', { name: 'Download My space (.zip)' }));
    expect(await screen.findByTestId('export-personal-archive-done')).toHaveTextContent(
      'Downloaded the archive of My space (.zip).',
    );
    expect(exportPersonalArchive).toHaveBeenLastCalledWith('ws-own');

    await fireEvent.click(screen.getByRole('button', { name: 'Download Lab (.zip)' }));
    expect(await screen.findByTestId('export-personal-data-problem')).toHaveTextContent(
      'Lab holds too much to download as one archive. The other spaces can still be downloaded one by one.',
    );
    expect(exportPersonalArchive).toHaveBeenLastCalledWith('ws-large');
    expect(exportPersonalArchive).toHaveBeenCalledTimes(3);
  });

  it('tells a part refused as too many in the plain line of the whole archive’s limit', async () => {
    const exportPersonalArchive = vi
      .fn<(workspaceId?: string) => Promise<Blob>>()
      .mockRejectedValueOnce(new BackendError(503, { reason: 'personal_export_too_long' }))
      .mockRejectedValueOnce(new BackendError(429, { reason: 'personal_export_rate_limited' }));
    render(PersonalPrivacySection, {
      props: {
        me: SAMPLE_ME,
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalArchive,
        archiveSpaces: [{ id: 'ws-lab', name: 'Lab' }],
        readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      },
    });

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    await fireEvent.click(await screen.findByTestId('export-archive-part'));
    expect(await screen.findByTestId('export-personal-data-problem')).toHaveTextContent(
      'Too many archive downloads. Please try again later.',
    );
    expect(exportPersonalArchive.mock.calls).toEqual([[undefined], ['ws-lab']]);
  });

  it('confirms the password for a space’s part and downloads that part', async () => {
    vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:test');
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => undefined);
    const exportPersonalArchive = vi
      .fn<(workspaceId?: string) => Promise<Blob>>()
      .mockRejectedValueOnce(new BackendError(503, { reason: 'personal_export_too_long' }))
      .mockRejectedValueOnce(new BackendError(403, { reason: 'password_confirmation_required' }))
      .mockResolvedValue(new Blob());
    const confirmPassword = vi.fn(() => Promise.resolve());
    render(PersonalPrivacySection, {
      props: {
        me: SAMPLE_ME,
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalArchive,
        archiveSpaces: [{ id: 'ws-lab', name: 'Lab' }],
        confirmPassword,
        readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      },
    });

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    await fireEvent.click(await screen.findByTestId('export-archive-part'));
    const form = await screen.findByTestId('export-archive-step-up');
    await fireEvent.input(screen.getByLabelText('Current password'), {
      target: { value: 'secret' },
    });
    await fireEvent.submit(form);
    expect(await screen.findByTestId('export-personal-archive-done')).toHaveTextContent(
      'Downloaded the archive of Lab (.zip).',
    );
    expect(exportPersonalArchive.mock.calls).toEqual([[undefined], ['ws-lab'], ['ws-lab']]);
  });

  it('offers a whole archive too large in parts, and says a part too large alone is', async () => {
    const tooLarge = new BackendError(503, { reason: 'personal_export_too_large' });
    const exportPersonalArchive = vi
      .fn<(workspaceId?: string) => Promise<Blob>>()
      .mockRejectedValue(tooLarge);
    render(PersonalPrivacySection, {
      props: {
        me: SAMPLE_ME,
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalArchive,
        archiveSpaces: [{ id: 'ws-lab', name: 'Lab' }],
        readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      },
    });

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    const parts = await screen.findByTestId('export-archive-parts');
    expect(parts).toHaveTextContent('Download it one space at a time instead');
    expect(screen.queryByTestId('export-personal-data-problem')).toBeNull();

    await fireEvent.click(screen.getByTestId('export-archive-part'));
    expect(await screen.findByTestId('export-personal-data-problem')).toHaveTextContent(
      'Lab alone is too large to download at once.',
    );
    expect(exportPersonalArchive.mock.calls).toEqual([[undefined], ['ws-lab']]);
  });

  it('sends an account without a password whose sign-in is old to its provider again', async () => {
    const exportPersonalArchive = vi
      .fn<(workspaceId?: string) => Promise<Blob>>()
      .mockRejectedValue(new BackendError(403, { reason: 'sign_in_again' }));
    const onSignInAgain = vi.fn<(orgId: string) => Promise<void>>(
      () => new Promise<void>(() => undefined),
    );
    render(PersonalPrivacySection, {
      props: {
        me: { ...SAMPLE_ME, hasPassword: false },
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalArchive,
        signInOrganizations: () =>
          Promise.resolve({ organizations: [{ orgId: 'org-acme', name: 'Acme' }], unread: 0 }),
        onSignInAgain,
        readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      },
    });

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    expect(await screen.findByTestId('export-personal-data-problem')).toHaveTextContent(
      'Sign in through single sign-on again, then download within five minutes.',
    );
    expect(screen.queryByTestId('export-archive-step-up')).toBeNull();
    const again = await screen.findByTestId('export-archive-sign-in-again');
    expect(again).toHaveTextContent('Sign in through single sign-on again');

    await fireEvent.click(again);
    expect(onSignInAgain.mock.calls).toEqual([['org-acme']]);
    expect(again).toBeDisabled();
    expect(exportPersonalArchive).toHaveBeenCalledTimes(1);
  });

  it('lets an account in two organizations with providers choose which to sign in again through', async () => {
    // Connected to the provider of the newer Beta alone, and in the older Acme by an
    // invitation: sending it to Acme's provider, the first of the two, fails each time.
    const exportPersonalArchive = vi
      .fn<(workspaceId?: string) => Promise<Blob>>()
      .mockRejectedValue(new BackendError(403, { reason: 'sign_in_again' }));
    const onSignInAgain = vi.fn<(orgId: string) => Promise<void>>(
      () => new Promise<void>(() => undefined),
    );
    render(PersonalPrivacySection, {
      props: {
        me: { ...SAMPLE_ME, hasPassword: false },
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalArchive,
        signInOrganizations: () =>
          Promise.resolve({
            organizations: [
              { orgId: 'org-acme', name: 'Acme' },
              { orgId: 'org-beta', name: 'Beta' },
            ],
            unread: 0,
          }),
        onSignInAgain,
        readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      },
    });

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    const choices = await screen.findAllByTestId('export-archive-sign-in-again');
    expect(choices.map((choice) => choice.textContent.trim())).toEqual([
      'Sign in again through Acme',
      'Sign in again through Beta',
    ]);
    expect(onSignInAgain).not.toHaveBeenCalled();

    await fireEvent.click(screen.getByRole('button', { name: 'Sign in again through Beta' }));
    expect(onSignInAgain.mock.calls).toEqual([['org-beta']]);
    for (const choice of choices) expect(choice).toBeDisabled();
  });
});

describe('PersonalPrivacySection’s sign-in choices', () => {
  /** Renders the section for an account without a password whose sign-in is old. */
  function renderOld(
    signInOrganizations: (signal?: AbortSignal) => Promise<SignInChoices>,
    onSignInAgain: (orgId: string) => Promise<void> = () => new Promise<void>(() => undefined),
  ) {
    const exportPersonalArchive = vi
      .fn<(workspaceId?: string) => Promise<Blob>>()
      .mockRejectedValue(new BackendError(403, { reason: 'sign_in_again' }));
    const rendered = render(PersonalPrivacySection, {
      props: {
        me: { ...SAMPLE_ME, hasPassword: false },
        locale: 'en',
        timeZone: 'UTC',
        exportPersonalArchive,
        signInOrganizations,
        onSignInAgain,
        readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      },
    });
    return { exportPersonalArchive, unmount: rendered.unmount };
  }

  it('says the organizations could not be read, and reads them again without the archive', async () => {
    const read = vi
      .fn<() => Promise<SignInChoices>>()
      .mockResolvedValueOnce({ organizations: [], unread: 2 })
      .mockResolvedValueOnce({ organizations: [{ orgId: 'org-acme', name: 'Acme' }], unread: 0 });
    const { exportPersonalArchive } = renderOld(read);

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    const unread = await screen.findByTestId('export-archive-providers-unread');
    expect(unread).toHaveTextContent("Your organizations' single sign-on could not be read.");
    expect(screen.queryByTestId('export-archive-sign-in-again')).toBeNull();
    expect(screen.queryByTestId('export-archive-no-provider')).toBeNull();

    await fireEvent.click(screen.getByTestId('export-archive-providers-retry'));
    expect(await screen.findByTestId('export-archive-sign-in-again')).toHaveTextContent(
      'Sign in through single sign-on again',
    );
    expect(screen.queryByTestId('export-archive-providers-unread')).toBeNull();
    expect(read).toHaveBeenCalledTimes(2);
    expect(exportPersonalArchive).toHaveBeenCalledTimes(1);
  });

  it('keeps the organizations that answered, named, and says some could not be read', async () => {
    renderOld(() =>
      Promise.resolve({ organizations: [{ orgId: 'org-acme', name: 'Acme' }], unread: 1 }),
    );

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    expect(await screen.findByTestId('export-archive-sign-in-again')).toHaveTextContent(
      'Sign in again through Acme',
    );
    expect(screen.getByTestId('export-archive-providers-unread')).toHaveTextContent(
      'The single sign-on of some of your organizations could not be read, so they are not listed.',
    );
  });

  it('says plainly when no organization signs in through a provider', async () => {
    renderOld(() => Promise.resolve({ organizations: [], unread: 0 }));

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    expect(await screen.findByTestId('export-archive-no-provider')).toHaveTextContent(
      'None of your organizations signs in through single sign-on.',
    );
    expect(screen.queryByTestId('export-archive-providers-unread')).toBeNull();
    expect(screen.queryByTestId('export-archive-sign-in-again')).toBeNull();
  });

  it('reads them again after the reading itself failed', async () => {
    const read = vi
      .fn<() => Promise<SignInChoices>>()
      .mockRejectedValueOnce(new Error('offline'))
      .mockResolvedValueOnce({ organizations: [{ orgId: 'org-acme', name: 'Acme' }], unread: 0 });
    renderOld(read);

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    await fireEvent.click(await screen.findByTestId('export-archive-providers-retry'));
    expect(await screen.findByTestId('export-archive-sign-in-again')).toBeInTheDocument();
  });

  it('shows a pending state while reading and settles when one organization hangs past its deadline', async () => {
    vi.useFakeTimers();
    try {
      const workspaces = [
        { id: 'w-acme', title: 'Acme', orgId: 'org-acme' },
        { id: 'w-hang', title: 'Stalled Org', orgId: 'org-hang' },
      ];
      renderOld((signal) =>
        signInChoices(
          workspaces,
          (orgId) => {
            if (orgId === 'org-acme') {
              return Promise.resolve({
                organization: { id: 'org-acme', name: 'Acme', oidc: true },
                registrationOpen: true,
              });
            }
            return new Promise(() => undefined);
          },
          { timeoutMs: 250, signal },
        ),
      );

      await fireEvent.click(screen.getByTestId('export-personal-archive'));
      expect(await screen.findByTestId('export-archive-providers-loading')).toHaveTextContent(
        "Reading your organizations' single sign-on",
      );
      expect(screen.queryByTestId('export-archive-sign-in-again')).toBeNull();
      expect(screen.queryByTestId('export-archive-providers-unread')).toBeNull();

      await vi.advanceTimersByTimeAsync(250);
      await waitFor(() => {
        expect(screen.queryByTestId('export-archive-providers-loading')).toBeNull();
        expect(screen.getByTestId('export-archive-sign-in-again')).toHaveTextContent(
          'Sign in again through Acme',
        );
        expect(screen.getByTestId('export-archive-providers-unread')).toHaveTextContent(
          'The single sign-on of some of your organizations could not be read, so they are not listed.',
        );
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('keeps already-loaded provider buttons usable while a retry is in flight and aborts on sign-in or unmount', async () => {
    const signals: AbortSignal[] = [];
    const onSignInAgain = vi.fn<(orgId: string) => Promise<void>>(
      () => new Promise<void>(() => undefined),
    );
    const read = vi
      .fn<(signal?: AbortSignal) => Promise<SignInChoices>>()
      .mockImplementationOnce((signal) => {
        if (signal) signals.push(signal);
        return Promise.resolve({
          organizations: [{ orgId: 'org-acme', name: 'Acme' }],
          unread: 1,
        });
      })
      .mockImplementationOnce((signal) => {
        if (signal) signals.push(signal);
        return new Promise<SignInChoices>(() => undefined);
      });
    const { unmount } = renderOld(read, onSignInAgain);

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    const acme = await screen.findByTestId('export-archive-sign-in-again');
    expect(acme).toHaveTextContent('Sign in again through Acme');

    const retry = screen.getByTestId('export-archive-providers-retry');
    await fireEvent.click(retry);
    expect(retry).toBeDisabled();
    expect(retry).toHaveTextContent('One moment…');
    // Already-loaded usable provider stays onscreen and clickable during retry.
    expect(screen.getByTestId('export-archive-sign-in-again')).not.toBeDisabled();
    expect(signals[1]?.aborted).toBe(false);

    await fireEvent.click(screen.getByTestId('export-archive-sign-in-again'));
    expect(onSignInAgain.mock.calls).toEqual([['org-acme']]);
    expect(signals[1]?.aborted).toBe(true);
    unmount();
  });

  it('aborts an in-flight provider lookup when unmounted', async () => {
    let seenSignal: AbortSignal | undefined;
    const { unmount } = renderOld((signal) => {
      seenSignal = signal;
      return new Promise<SignInChoices>(() => undefined);
    });

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    expect(await screen.findByTestId('export-archive-providers-loading')).toBeInTheDocument();
    expect(seenSignal?.aborted).toBe(false);

    unmount();
    expect(seenSignal?.aborted).toBe(true);
  });

  it('merges newly answered organizations on partial retry without dropping earlier answers', async () => {
    const read = vi
      .fn<(signal?: AbortSignal) => Promise<SignInChoices>>()
      .mockResolvedValueOnce({
        organizations: [{ orgId: 'org-acme', name: 'Acme' }],
        unread: 1,
      })
      .mockResolvedValueOnce({
        organizations: [{ orgId: 'org-beta', name: 'Beta' }],
        unread: 1,
      })
      .mockResolvedValueOnce({
        organizations: [{ orgId: 'org-beta', name: 'Beta' }],
        unread: 0,
      });
    renderOld(read);

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    expect(await screen.findByTestId('export-archive-sign-in-again')).toHaveTextContent(
      'Sign in again through Acme',
    );

    // Partial retry where Beta answers while Acme times out keeps BOTH buttons.
    await fireEvent.click(screen.getByTestId('export-archive-providers-retry'));
    await waitFor(() => {
      const buttons = screen.getAllByTestId('export-archive-sign-in-again');
      expect(buttons.map((b) => b.textContent.trim())).toEqual([
        'Sign in again through Acme',
        'Sign in again through Beta',
      ]);
    });
    expect(screen.getByTestId('export-archive-providers-unread')).toBeInTheDocument();

    // Authoritative full read (unread === 0) replaces with exact current providers.
    await fireEvent.click(screen.getByTestId('export-archive-providers-retry'));
    await waitFor(() => {
      expect(screen.queryByTestId('export-archive-providers-unread')).toBeNull();
      expect(screen.getByTestId('export-archive-sign-in-again')).toHaveTextContent(
        'Sign in through single sign-on again',
      );
    });
  });

  it('removes an organization confirmed to have OIDC disabled during retry while preserving still-unread ones', async () => {
    const workspaces = [
      { id: 'w-a', title: 'Acme', orgId: 'org-acme' },
      { id: 'w-b', title: 'Beta', orgId: 'org-beta' },
      { id: 'w-c', title: 'Gamma', orgId: 'org-gamma' },
    ];
    let attempt = 0;
    const read = (signal?: AbortSignal) => {
      attempt += 1;
      return signInChoices(
        workspaces,
        (orgId) => {
          if (attempt === 1) {
            if (orgId === 'org-acme') {
              return Promise.resolve({
                organization: { id: 'org-acme', name: 'Acme', oidc: true },
                registrationOpen: true,
              });
            }
            if (orgId === 'org-gamma') {
              return Promise.resolve({
                organization: { id: 'org-gamma', name: 'Gamma', oidc: true },
                registrationOpen: true,
              });
            }
            return Promise.reject(new Error('beta down'));
          }
          // Retry: Acme now has OIDC disabled, Gamma times out (still unread), Beta still fails.
          if (orgId === 'org-acme') {
            return Promise.resolve({
              organization: { id: 'org-acme', name: 'Acme', oidc: false },
              registrationOpen: true,
            });
          }
          return Promise.reject(new Error('still failing'));
        },
        { signal },
      );
    };
    renderOld(read);

    await fireEvent.click(screen.getByTestId('export-personal-archive'));
    await waitFor(() => {
      expect(
        screen.getAllByTestId('export-archive-sign-in-again').map((b) => b.textContent.trim()),
      ).toEqual(['Sign in again through Acme', 'Sign in again through Gamma']);
    });

    await fireEvent.click(screen.getByTestId('export-archive-providers-retry'));
    await waitFor(() => {
      const buttons = screen.getAllByTestId('export-archive-sign-in-again');
      // Acme confirmed `oidc: false` -> removed immediately; Gamma failed on retry -> preserved.
      expect(buttons.map((b) => b.textContent.trim())).toEqual(['Sign in again through Gamma']);
    });
    expect(screen.getByTestId('export-archive-providers-unread')).toBeInTheDocument();
  });
});

describe('PersonalPrivacySection asked for by name', () => {
  it('comes into view where the yearly notice’s link opened the settings', async () => {
    const scrolled = vi.fn();
    Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', {
      value: scrolled,
      configurable: true,
    });
    render(PersonalPrivacySection, {
      props: {
        me: SAMPLE_ME,
        locale: 'en',
        timeZone: 'UTC',
        readCollectionNotice: () => Promise.resolve(INVITED),
        reveal: true,
      },
    });
    expect(scrolled).toHaveBeenCalledWith({ block: 'nearest' });
    expect(await screen.findAllByTestId('collection-source')).toHaveLength(2);
  });
});

describe('CollectionSources', () => {
  it('names each source, its organization or provider, since when and what for, in English', async () => {
    render(CollectionSources, {
      props: { read: () => Promise.resolve(INVITED), locale: 'en', timeZone: 'UTC' },
    });
    const sources = await screen.findAllByTestId('collection-source');
    expect(sources.map((source) => source.dataset.kind)).toEqual(['invitation', 'oidc']);
    expect(sources[0]).toHaveTextContent(
      'A person in <b>Acme</b> entered your email address to invite you.',
    );
    expect(sources[0]?.querySelector('b')).toBeNull();
    expect(sources[0]).toHaveTextContent('Since Jan 10, 2026');
    expect(sources[0]).toHaveTextContent('Used to deliver the invitation and let you in.');
    expect(sources[1]).toHaveTextContent('The sign-in provider of an organization gave');
    expect(sources[1]).toHaveTextContent('Provider: login.example.test');
    expect(screen.getByTestId('collection-suspend-right')).toHaveTextContent('Article 37');
    expect(screen.getByTestId('collection-privacy-link')).toHaveAttribute(
      'href',
      'https://fvoci.example/privacy',
    );
  });

  it('says it in Korean, sends to the operator without a policy, and reads again after a failure', async () => {
    void setLocale('ko', { reload: false });
    const read = vi
      .fn<() => Promise<CollectionNotice>>()
      .mockRejectedValueOnce(new Error('offline'))
      .mockResolvedValueOnce(SAMPLE_PACKAGE.collectionNotice);
    render(CollectionSources, { props: { read, locale: 'ko', timeZone: 'Asia/Seoul' } });
    const problem = await screen.findByTestId('collection-sources-problem');
    expect(problem).toHaveTextContent('개인정보를 받은 곳을 불러오지 못했습니다.');
    await fireEvent.click(screen.getByRole('button', { name: '다시 시도' }));
    const [source] = await screen.findAllByTestId('collection-source');
    expect(source).toHaveTextContent('계정을 만들면서 직접 입력했습니다.');
    expect(screen.getByTestId('collection-suspend-right')).toHaveTextContent(
      '이 서버의 운영자에게 요청하세요.',
    );
    expect(screen.queryByTestId('collection-privacy-link')).toBeNull();
    expect(read).toHaveBeenCalledTimes(2);
  });

  it('blocks unsafe javascript: and data: privacyUrl values and falls back to operator copy', async () => {
    for (const badUrl of ['javascript:alert(1)', 'data:text/html,<script>alert(1)</script>']) {
      render(CollectionSources, {
        props: {
          read: () =>
            Promise.resolve({
              ...INVITED,
              suspensionRight: { ...INVITED.suspensionRight, privacyUrl: badUrl },
            }),
          locale: 'en',
          timeZone: 'UTC',
        },
      });
      await screen.findAllByTestId('collection-source');
      expect(screen.queryByTestId('collection-privacy-link')).toBeNull();
      expect(screen.getByTestId('collection-suspend-right')).toHaveTextContent(
        'Ask the operator of this server.',
      );
      cleanup();
    }

    render(CollectionSources, {
      props: {
        read: () =>
          Promise.resolve({
            ...INVITED,
            suspensionRight: { ...INVITED.suspensionRight, privacyUrl: '/privacy' },
          }),
        locale: 'en',
        timeZone: 'UTC',
      },
    });
    await screen.findAllByTestId('collection-source');
    expect(screen.getByTestId('collection-privacy-link')).toHaveAttribute('href', '/privacy');
  });

  it('opens the settings at the part an address asks for, once', () => {
    expect(settingsPartAsked('?settings=privacy')).toBe('privacy');
    expect(settingsPartAsked('?settings=security')).toBe('security');
    expect(settingsPartAsked('?settings=other')).toBeUndefined();
    expect(settingsPartAsked('')).toBeUndefined();
    expect(withoutSettingsPartAsked('https://fvoci.example/?settings=privacy&x=1#top')).toBe(
      '/?x=1#top',
    );
    expect(withoutSettingsPartAsked('https://fvoci.example/?settings=security')).toBe('/');
    expect(withoutSettingsPartAsked('https://fvoci.example/?settings=other')).toBeUndefined();
    expect(withoutSettingsPartAsked('https://fvoci.example/w/1')).toBeUndefined();
  });
});

describe('ReconsentBanner', () => {
  it('renders policy links in Korean and English and records re-consent on Agree', async () => {
    void setLocale('ko', { reload: false });
    const onAgree = vi.fn(() => Promise.resolve());
    const policy: LegalPolicy = {
      terms: '/terms',
      privacy: '/privacy',
      termsVersion: '2026-04-01',
      privacyVersion: '2026-04-01',
    };

    render(ReconsentBanner, {
      props: {
        policy,
        status: { required: true, termsChanged: true, privacyChanged: true },
        onAgree,
      },
    });

    const banner = screen.getByTestId('reconsent-banner');
    expect(banner).toHaveTextContent('2026-04-01');
    expect(screen.getByTestId('reconsent-terms-link')).toHaveAttribute('href', '/terms');
    expect(screen.getByTestId('reconsent-privacy-link')).toHaveAttribute('href', '/privacy');
    expect(screen.getByTestId('reconsent-agree')).toHaveTextContent('동의하기');

    await fireEvent.click(screen.getByTestId('reconsent-agree'));
    await waitFor(() => {
      expect(onAgree).toHaveBeenCalledOnce();
    });
  });

  it('blocks unsafe javascript: and data: links via defense-in-depth legalHref filtering', () => {
    const onAgree = vi.fn(() => Promise.resolve());
    const policy: LegalPolicy = {
      terms: 'javascript:alert(1)',
      privacy: 'data:text/html,<script>alert(1)</script>',
      termsVersion: '2026-05-01',
      privacyVersion: '2026-05-01',
    };

    render(ReconsentBanner, {
      props: {
        policy,
        status: { required: true, termsChanged: true, privacyChanged: true },
        onAgree,
      },
    });

    expect(screen.getByTestId('reconsent-banner')).toBeInTheDocument();
    expect(screen.queryByTestId('reconsent-terms-link')).toBeNull();
    expect(screen.queryByTestId('reconsent-privacy-link')).toBeNull();
  });
});
