/**
 * The providers `PersonalPrivacySection` offers an old sign-in to go through again:
 * read organization by organization, some unread, late or gone. The rest of the
 * section is in `personal-privacy.test.ts`.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { signInChoices } from '../../../src/app/sign-in-organizations.ts';
import PersonalPrivacySection from '$lib/features/account/PersonalPrivacySection.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { BackendError, type SignInChoices } from '$lib/state/backend.ts';
import { SAMPLE_ME, SAMPLE_PACKAGE } from './personal-privacy.support.ts';

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
  vi.restoreAllMocks();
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
