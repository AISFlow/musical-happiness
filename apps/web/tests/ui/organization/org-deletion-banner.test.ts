/**
 * The banner of organizations that wait to be deleted: taking one back, and an
 * organization that takes no password sending its administrator through its
 * provider first, whose session alone takes it back.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { setLocale } from '$lib/i18n/paraglide/runtime.js';

import OrgDeletionBanner from '$lib/features/organization/OrgDeletionBanner.svelte';
import { BackendError } from '$lib/state/backend.ts';
import type { OrgDeletion, Security } from '$lib/state/security.ts';

afterEach(cleanup);

const WAITING: OrgDeletion = {
  orgId: 'org-a',
  name: 'Acme',
  graceDays: 30,
  requirePasskey: false,
  scheduled: { requestedAt: 0, purgeAfter: Date.UTC(2027, 0, 6) },
};

function mount(
  cancelOrgDeletion: Security['cancelOrgDeletion'],
  signedIn: <T>(doing: () => Promise<T>) => Promise<T> = (doing) => doing(),
) {
  void setLocale('en', { reload: false });
  const security = { cancelOrgDeletion } as unknown as Security;
  const onCancelled = vi.fn();
  const onProvider = vi.fn(() => Promise.resolve());
  render(OrgDeletionBanner, {
    waiting: [WAITING],
    locale: 'en',
    security: () => Promise.resolve(security),
    signedIn,
    confirmPassword: () => Promise.resolve(),
    onCancelled,
    onProvider,
  });
  return { onCancelled, onProvider };
}

describe('OrgDeletionBanner', () => {
  it('takes the deletion back', async () => {
    const cancel = vi.fn(() => Promise.resolve());
    const { onCancelled, onProvider } = mount(cancel);
    await fireEvent.click(screen.getByTestId('org-deletion-cancel'));
    await waitFor(() => {
      expect(onCancelled).toHaveBeenCalledOnce();
    });
    expect(cancel).toHaveBeenCalledWith('org-a');
    expect(onProvider).not.toHaveBeenCalled();
  });

  it('sends the reader through the provider of an organization that takes no password', async () => {
    const refused = new BackendError(401, { reason: 'sso_required', orgId: 'org-a' });
    const { onCancelled, onProvider } = mount(() => Promise.reject(refused));
    await fireEvent.click(screen.getByTestId('org-deletion-cancel'));
    await waitFor(() => {
      expect(onProvider).toHaveBeenCalledWith('org-a');
    });
    expect(onCancelled).not.toHaveBeenCalled();
    expect(screen.queryByTestId('org-deletion-problem')).toBeNull();
  });

  it('routes cancelOrgDeletion through signedIn so expired sessions transition cleanly', async () => {
    const expired = new BackendError(401, { detail: 'session expired' });
    let signedInCalls = 0;
    const signedIn = <T>(doing: () => Promise<T>): Promise<T> => {
      signedInCalls += 1;
      return doing();
    };
    const { onCancelled, onProvider } = mount(() => Promise.reject(expired), signedIn);
    await fireEvent.click(screen.getByTestId('org-deletion-cancel'));
    await waitFor(() => {
      expect(signedInCalls).toBe(1);
    });
    expect(onCancelled).not.toHaveBeenCalled();
    expect(onProvider).not.toHaveBeenCalled();
  });
});
