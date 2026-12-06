/** Verified email-domain management for organization OIDC SSO settings. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OrgSsoDomains from '$lib/features/organization/OrgSsoDomains.svelte';
import { BackendError } from '$lib/state/backend.ts';
import type { DomainVerificationMethod, OrgVerifiedDomain } from '$lib/state/oidc.ts';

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
  it('claims, displays DNS TXT instructions, verifies, and removes a domain', async () => {
    let list: OrgVerifiedDomain[] = [];
    const read = vi.fn(() => Promise.resolve([...list]));
    const claim = vi.fn(async (domain: string) => {
      const created = pendingDomain(domain);
      list = [created];
      return created;
    });
    const verify = vi.fn(async (id: string, _method: DomainVerificationMethod) => {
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

    await fireEvent.click(screen.getByTestId('sso-domain-verify-dns'));
    expect(verify).toHaveBeenCalledExactlyOnceWith('dom-1', 'dns_txt');
    await waitFor(() => {
      expect(screen.getByTestId('sso-domain-status')).toHaveTextContent('Verified');
    });
    expect(screen.queryByTestId('sso-domain-token')).toBeNull();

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
