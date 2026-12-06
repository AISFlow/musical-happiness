/** Verified email-domain management for organization OIDC SSO settings. */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OrgSsoDomains from '$lib/features/organization/OrgSsoDomains.svelte';
import { BackendError } from '$lib/state/backend.ts';
import type { OrgVerifiedDomain } from '$lib/state/oidc.ts';

afterEach(cleanup);

function pendingDomain(domain = 'acme.example'): OrgVerifiedDomain {
  return {
    id: 'dom-1',
    domain,
    verificationToken: 'fvoci-sso-verify=test-token-1234',
    txtRecordName: `_fvoci-sso.${domain}`,
    verifiedAt: null,
    createdAt: 1,
  };
}

describe('OrgSsoDomains', () => {
  it('claims, displays DNS TXT instructions, verifies, and confirms removal of verified domains', async () => {
    let list: OrgVerifiedDomain[] = [];
    const read = vi.fn(() => Promise.resolve([...list]));
    const claim = vi.fn(async (domain: string) => {
      const created = pendingDomain(domain);
      list = [created];
      return created;
    });
    const verify = vi.fn(async (id: string) => {
      const verified = { ...pendingDomain(), id, verifiedAt: 42 };
      list = [verified];
      return verified;
    });
    const remove = vi.fn(async (id: string) => {
      list = list.filter((item) => item.id !== id);
    });

    render(OrgSsoDomains, { props: { read, claim, verify, remove } });
    expect(await screen.findByText('No domains claimed yet.')).toBeInTheDocument();

    await fireEvent.input(screen.getByTestId('sso-domain-input'), {
      target: { value: 'acme.example' },
    });
    await fireEvent.click(screen.getByTestId('sso-domain-add'));
    expect(claim).toHaveBeenCalledExactlyOnceWith('acme.example');
    expect(await screen.findByTestId('sso-domain-token')).toHaveTextContent(
      'fvoci-sso-verify=test-token-1234',
    );
    expect(screen.getByTestId('sso-domain-status')).toHaveTextContent('Pending verification');
    expect(screen.queryByTestId('sso-domain-verify-email')).toBeNull();

    await fireEvent.click(screen.getByTestId('sso-domain-verify-dns'));
    expect(verify).toHaveBeenCalledExactlyOnceWith('dom-1');
    await waitFor(() => {
      expect(screen.getByTestId('sso-domain-status')).toHaveTextContent('Verified');
    });
    expect(screen.queryByTestId('sso-domain-token')).toBeNull();

    // Removing a verified domain requires confirmation via ConfirmDialog.
    await fireEvent.click(screen.getByTestId('sso-domain-delete'));
    expect(remove).not.toHaveBeenCalled();
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('Remove acme.example?');
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Remove' }));
    expect(remove).toHaveBeenCalledExactlyOnceWith('dom-1');
    expect(await screen.findByText('No domains claimed yet.')).toBeInTheDocument();
  });

  it('removes pending claims directly and clears stale load errors on retry', async () => {
    let list: OrgVerifiedDomain[] = [pendingDomain('pending.example')];
    const read = vi
      .fn<() => Promise<OrgVerifiedDomain[]>>()
      .mockRejectedValueOnce(new BackendError(500, { detail: 'temporary outage' }))
      .mockImplementation(() => Promise.resolve([...list]));
    const remove = vi.fn(async (id: string) => {
      list = list.filter((item) => item.id !== id);
    });

    render(OrgSsoDomains, {
      props: {
        read,
        claim: () => Promise.reject(new Error('unused')),
        verify: () => Promise.reject(new Error('unused')),
        remove,
      },
    });
    const retry = await screen.findByRole('button', { name: 'Try again' });
    expect(screen.getByTestId('sso-domains-problem')).toHaveTextContent(
      /Could not read or save the SSO settings/,
    );
    await fireEvent.click(retry);
    expect(await screen.findByTestId('sso-domain-item')).toBeInTheDocument();
    expect(screen.getByTestId('sso-domains-problem')).toHaveTextContent('');

    await fireEvent.click(screen.getByTestId('sso-domain-delete'));
    expect(remove).toHaveBeenCalledExactlyOnceWith('dom-1');
    expect(await screen.findByText('No domains claimed yet.')).toBeInTheDocument();
  });

  it('surfaces plan_limit and domain_claimed refusals cleanly', async () => {
    const claim = vi
      .fn<(domain: string) => Promise<OrgVerifiedDomain>>()
      .mockRejectedValueOnce(new BackendError(403, { reason: 'plan_limit' }))
      .mockRejectedValueOnce(new BackendError(409, { reason: 'domain_claimed' }));
    render(OrgSsoDomains, {
      props: {
        read: () => Promise.resolve([]),
        claim,
        verify: () => Promise.reject(new Error('unused')),
        remove: () => Promise.resolve(),
      },
    });
    await screen.findByText('No domains claimed yet.');

    await fireEvent.input(screen.getByTestId('sso-domain-input'), {
      target: { value: 'acme.example' },
    });
    await fireEvent.click(screen.getByTestId('sso-domain-add'));
    expect(await screen.findByTestId('sso-domains-problem')).toHaveTextContent(
      /plan does not let it require single sign-on/,
    );

    await fireEvent.click(screen.getByTestId('sso-domain-add'));
    await waitFor(() => {
      expect(screen.getByTestId('sso-domains-problem')).toHaveTextContent(
        /already claimed or verified/,
      );
    });
  });
});
