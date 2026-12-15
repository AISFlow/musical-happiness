/**
 * Removing a member on the organization screen: hidden on the administrator's
 * own row, confirmed before sending, shows 409 refusal reasons clearly, and
 * refreshes the list when the member is already gone (404). The policies: the
 * switch of API tokens only while single sign-on is required, and a name being
 * typed that stays through the other changes.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OrgPage from '$lib/features/organization/OrgPage.svelte';
import { BackendError } from '$lib/state/backend.ts';
import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';
import type { OidcProvider } from '$lib/state/oidc.ts';
import {
  cloneCatalog,
  computeMemoryMeters,
  quoteMemoryPlan,
} from '$lib/state/memory/plan-catalog.ts';
import type {
  Organization,
  Organizations,
  OrgMember,
  OrgMembersQuery,
} from '$lib/state/organization.ts';
import type { OrgUsage, PlanQuoteRequest } from '$lib/state/plan-types.ts';

afterEach(cleanup);

const ADA: OrgMember = { userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' };
const BEA: OrgMember = { userId: 'u2', username: 'bea', displayName: 'Bea', role: 'member' };

function sampleUsage(memberCount: number): OrgUsage {
  const entitlements = {
    maxMembers: 5,
    maxStorageBytes: 1024,
    maxFileBytes: 256,
    formSubmissionsPerMonth: 20,
    workspaceMailPerMonth: 100,
    canRequireSso: false,
    maxApiTokensPerMember: 1,
    maxOrgWebhooks: 0,
    canHideFormBadge: false,
    canExportAuditLog: false,
    trashRetentionDays: 7,
    canUseByokEmbeddings: true,
    canUseHostedEmbeddings: false,
    canEnforcePrivateEmbeddings: false,
    canUseHwpRag: true,
    canEditHwpStudio: false,
    canIngestDoiArxiv: true,
    canUseFsrs: true,
    canSealRevisions: false,
    canUseBoardAutomations: false,
    canUseOrgWebhooks: false,
    canManageEnterprisePolicies: false,
  };
  const usage = {
    members: memberCount,
    storageBytes: 0,
    formSubmissions: 0,
    workspaceMail: 0,
  };
  return {
    enforced: true,
    tier: 'free',
    billingMode: 'flat',
    licensedSeats: null,
    entitlements,
    usage,
    meters: computeMemoryMeters(entitlements, usage),
    period: '2026-12',
    resetsAt: Date.UTC(2027, 0, 1),
    tiers: [],
    canRequestEdu: true,
    eduVerifiedAt: null,
    eduStatus: 'requestable',
  };
}

function apiWith(
  members: OrgMember[],
  removeMember: Organizations['removeMember'] = vi.fn(() => Promise.resolve()),
  usage?: Organizations['usage'],
): { api: Organizations; removeMember: Organizations['removeMember'] } {
  const api = {
    organization: () =>
      Promise.resolve({ id: 'o1', name: 'Acme', publicLinks: true, defaultWorkspaceId: 'w1' }),
    workspaces: () => Promise.resolve([]),
    members: () => Promise.resolve({ members: [...members], nextCursor: null }),
    records: () => Promise.resolve([]),
    oidcProvider: () => Promise.resolve(undefined),
    oidcDomains: () => Promise.resolve([]),
    usage: usage ?? (() => Promise.resolve(sampleUsage(members.length))),
    quotePlan: (_id: string, req: PlanQuoteRequest) => Promise.resolve(quoteMemoryPlan(req)),
    removeMember,
  } as unknown as Organizations;
  return { api, removeMember };
}

async function mount(
  members: OrgMember[],
  removeMember?: Organizations['removeMember'],
  usage?: Organizations['usage'],
) {
  const made = apiWith(members, removeMember, usage);
  const admin = new OrgAdmin(made.api, 'o1');
  await admin.load();
  render(OrgPage, {
    props: {
      admin,
      locale: 'en-US',
      meId: 'u1',
      homeHref: '/',
      workspaceHref: (id: string) => `/w/${id}`,
      onSsoSignIn: () => Promise.resolve(),
    },
  });
  return { admin, removeMember: made.removeMember };
}

describe('removing a member from the organization screen', () => {
  it('hides Remove on the reader’s own row and confirms before removing another member', async () => {
    const members = [ADA, BEA];
    const removeMember = vi.fn<Organizations['removeMember']>(() => {
      members.splice(1, 1);
      return Promise.resolve();
    });
    await mount(members, removeMember);

    const list = screen.getByTestId('org-members');
    const ownRow = list.querySelector<HTMLElement>('[data-username="ada"]');
    const otherRow = list.querySelector<HTMLElement>('[data-username="bea"]');
    if (!ownRow || !otherRow) throw new Error('expected member rows');
    expect(within(ownRow).queryByRole('button', { name: /Remove/ })).toBeNull();

    await fireEvent.click(within(otherRow).getByRole('button', { name: /Remove Bea/ }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('Remove Bea (@bea) from the organization?');
    expect(removeMember).not.toHaveBeenCalled();

    await fireEvent.click(within(dialog).getByRole('button', { name: 'Remove' }));
    expect(removeMember).toHaveBeenCalledExactlyOnceWith('o1', 'u2');
    await waitFor(() => {
      expect(screen.getByTestId('org-members')).not.toHaveTextContent('@bea');
    });
  });

  it('shows a clear refusal message on 409 and reloads the member list on 404', async () => {
    const members = [ADA, BEA];
    const removeMember = vi
      .fn<Organizations['removeMember']>()
      .mockRejectedValueOnce(new BackendError(409, { reason: 'sole_org_admin' }))
      .mockImplementationOnce(() => {
        members.splice(1, 1);
        return Promise.reject(new BackendError(404));
      });
    await mount(members, removeMember);

    const list = screen.getByTestId('org-members');
    await fireEvent.click(within(list).getByRole('button', { name: /Remove Bea/ }));
    await fireEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Remove' }),
    );
    expect(await screen.findByTestId('org-refusal')).toHaveTextContent(
      'This organization must keep an administrator.',
    );

    await fireEvent.click(within(list).getByRole('button', { name: /Remove Bea/ }));
    await fireEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Remove' }),
    );
    expect(await screen.findByTestId('org-refusal')).toHaveTextContent('It is not there any more.');
    await waitFor(() => {
      expect(screen.getByTestId('org-members')).not.toHaveTextContent('@bea');
    });
  });

  it('hides Remove buttons when meId is unknown', async () => {
    const admin = new OrgAdmin(apiWith([ADA, BEA]).api, 'o1');
    await admin.load();
    render(OrgPage, {
      props: {
        admin,
        locale: 'en-US',
        meId: undefined,
        homeHref: '/',
        workspaceHref: (id: string) => `/w/${id}`,
        onSsoSignIn: () => Promise.resolve(),
      },
    });
    const list = screen.getByTestId('org-members');
    expect(within(list).queryByRole('button', { name: /Remove/ })).toBeNull();
  });

  it('re-reads organization usage when a member is removed', async () => {
    const members = [ADA, BEA];
    const removeMember = vi.fn<Organizations['removeMember']>(() => {
      members.splice(1, 1);
      return Promise.resolve();
    });
    const usage = vi.fn<Organizations['usage']>(() => Promise.resolve(sampleUsage(members.length)));
    await mount(members, removeMember, usage);

    await waitFor(() => {
      expect(screen.getByTestId('org-usage')).toHaveTextContent('2 of 5');
    });
    expect(usage).toHaveBeenCalledTimes(1);

    await fireEvent.click(
      within(screen.getByTestId('org-members')).getByRole('button', { name: /Remove Bea/ }),
    );
    await fireEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Remove' }),
    );

    await waitFor(() => {
      expect(screen.getByTestId('org-members')).not.toHaveTextContent('@bea');
      expect(screen.getByTestId('org-usage')).toHaveTextContent('1 of 5');
    });
    expect(usage).toHaveBeenCalledTimes(2);
  });

  it('pages members with cursor and filters server-side without remounting OrgUsage', async () => {
    const CARA: OrgMember = { userId: 'u3', username: 'cara', displayName: 'Cara', role: 'member' };
    const membersSpy = vi.fn<Organizations['members']>((_orgId, query?: OrgMembersQuery) => {
      if (query?.q === 'cara') {
        return Promise.resolve({ members: [CARA], nextCursor: null });
      }
      if (query?.q === 'nobody') {
        return Promise.resolve({ members: [], nextCursor: null });
      }
      if (query?.cursor === 'c1') {
        return Promise.resolve({ members: [BEA, CARA], nextCursor: null });
      }
      return Promise.resolve({ members: [ADA], nextCursor: 'c1' });
    });
    const usageSpy = vi.fn<Organizations['usage']>(() => Promise.resolve(sampleUsage(3)));
    const api = {
      organization: () =>
        Promise.resolve({ id: 'o1', name: 'Acme', publicLinks: true, defaultWorkspaceId: 'w1' }),
      workspaces: () => Promise.resolve([]),
      members: membersSpy,
      records: () => Promise.resolve([]),
      oidcProvider: () => Promise.resolve(undefined),
      oidcDomains: () => Promise.resolve([]),
      usage: usageSpy,
      quotePlan: (_id: string, req: PlanQuoteRequest) => Promise.resolve(quoteMemoryPlan(req)),
    } as unknown as Organizations;
    const admin = new OrgAdmin(api, 'o1');
    await admin.load();
    render(OrgPage, {
      props: {
        admin,
        locale: 'en-US',
        meId: 'u1',
        homeHref: '/',
        workspaceHref: (id: string) => `/w/${id}`,
        onSsoSignIn: () => Promise.resolve(),
      },
    });

    await screen.findByTestId('org-usage');
    expect(screen.getByTestId('org-members')).toHaveTextContent('@ada');
    expect(screen.getByTestId('org-members')).not.toHaveTextContent('@bea');

    // Load next cursor page with focus on the Load more button -> button disappears and focus moves to first appended row.
    const loadMoreBtn = screen.getByTestId('org-members-load-more');
    loadMoreBtn.focus();
    await fireEvent.click(loadMoreBtn);
    await waitFor(() => {
      expect(screen.getByTestId('org-members')).toHaveTextContent('@bea');
      expect(screen.getByTestId('org-members')).toHaveTextContent('@cara');
      expect(screen.queryByTestId('org-members-load-more')).toBeNull();
      expect(document.activeElement).not.toBe(document.body);
      expect(document.activeElement?.closest('li')).toHaveAttribute('data-username', 'bea');
    });

    // Server-side search via submit.
    const searchInput = screen.getByTestId('org-members-search');
    const searchForm = searchInput.closest('form');
    if (!searchForm) throw new Error('expected search form');
    await fireEvent.input(searchInput, { target: { value: 'cara' } });
    await fireEvent.submit(searchForm);
    await waitFor(() => {
      expect(screen.getByTestId('org-members')).toHaveTextContent('@cara');
      expect(screen.getByTestId('org-members')).not.toHaveTextContent('@ada');
    });

    // Empty search result shows search-specific empty copy; clear returns focus to input.
    await fireEvent.input(searchInput, { target: { value: 'nobody' } });
    await fireEvent.submit(searchForm);
    expect(await screen.findByTestId('org-members-empty')).toHaveTextContent(
      'No matching members.',
    );

    // Clear search restores page 1 and focuses the search input.
    await fireEvent.click(screen.getByTestId('org-members-search-clear'));
    await waitFor(() => {
      expect(screen.getByTestId('org-members')).toHaveTextContent('@ada');
    });
    expect(document.activeElement).toBe(searchInput);

    // Usage was read only once — never remounted during search or load-more.
    expect(usageSpy).toHaveBeenCalledTimes(1);
  });

  it('displays token owner name beyond page 1 directly from token payload and in revoke dialog', async () => {
    const revokeSpy = vi.fn(() => Promise.resolve());
    const tokens = [
      {
        id: 'tok-late',
        userId: 'u-page-2',
        ownerUsername: 'latejoiner',
        ownerDisplayName: 'Late Joiner',
        name: 'Deploy Bot',
        tokenPrefix: 'fvoci_pat_abc123',
        scope: 'write' as const,
        workspaces: [{ workspaceId: 'w1', orgId: 'o1', name: 'Core' }],
        createdAt: Date.UTC(2026, 5, 1),
        expiresAt: Date.UTC(2026, 8, 1),
      },
      {
        id: 'tok-erased',
        userId: 'u-erased',
        ownerUsername: null,
        ownerDisplayName: null,
        name: 'Legacy Bot',
        tokenPrefix: 'fvoci_pat_def456',
        scope: 'read' as const,
        workspaces: [{ workspaceId: 'w1', orgId: 'o1', name: 'Core' }],
        createdAt: Date.UTC(2026, 5, 1),
        expiresAt: Date.UTC(2026, 8, 1),
      },
    ];
    const api = {
      organization: () =>
        Promise.resolve({ id: 'o1', name: 'Acme', publicLinks: true, defaultWorkspaceId: 'w1' }),
      workspaces: () => Promise.resolve([]),
      // Only page 1 (ADA) is loaded — neither u-page-2 nor u-erased is in admin.members.
      members: () => Promise.resolve({ members: [ADA], nextCursor: 'c1' }),
      records: () => Promise.resolve([]),
      oidcProvider: () => Promise.resolve(undefined),
      oidcDomains: () => Promise.resolve([]),
      usage: () => Promise.resolve(sampleUsage(51)),
      quotePlan: (_id: string, req: PlanQuoteRequest) => Promise.resolve(quoteMemoryPlan(req)),
      apiTokens: {
        list: () => Promise.resolve(tokens),
        revoke: revokeSpy,
      },
    } as unknown as Organizations;
    const admin = new OrgAdmin(api, 'o1');
    await admin.load();
    render(OrgPage, {
      props: {
        admin,
        locale: 'en-US',
        meId: 'u1',
        homeHref: '/',
        workspaceHref: (id: string) => `/w/${id}`,
        onSsoSignIn: () => Promise.resolve(),
      },
    });

    const rows = await screen.findAllByTestId('org-api-token');
    const [firstRow, secondRow] = rows;
    if (!firstRow || !secondRow) throw new Error('expected token rows');
    expect(firstRow).toHaveTextContent("Late Joiner (@latejoiner)'s token");
    expect(secondRow).toHaveTextContent("Unknown user's token");

    await fireEvent.click(
      within(firstRow).getByRole('button', {
        name: /Take out: Deploy Bot \(Late Joiner \(@latejoiner\)\)/,
      }),
    );
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('Late Joiner (@latejoiner)');
  });

  it('hides empty-state message during a member search error and refreshes usage when reload sees member count change', async () => {
    let roster: OrgMember[] = [ADA];
    const membersSpy = vi.fn<Organizations['members']>((_orgId, query?: OrgMembersQuery) => {
      if (query?.q === 'boom') return Promise.reject(new BackendError(500));
      return Promise.resolve({ members: [...roster], nextCursor: null });
    });
    const usageSpy = vi.fn<Organizations['usage']>(() =>
      Promise.resolve(sampleUsage(roster.length)),
    );
    const api = {
      organization: () =>
        Promise.resolve({ id: 'o1', name: 'Acme', publicLinks: true, defaultWorkspaceId: 'w1' }),
      workspaces: () => Promise.resolve([]),
      members: membersSpy,
      records: () => Promise.resolve([]),
      oidcProvider: () => Promise.resolve(undefined),
      oidcDomains: () => Promise.resolve([]),
      usage: usageSpy,
      quotePlan: (_id: string, req: PlanQuoteRequest) => Promise.resolve(quoteMemoryPlan(req)),
      apiTokens: { list: () => Promise.resolve([]), revoke: () => Promise.resolve() },
    } as unknown as Organizations;
    const admin = new OrgAdmin(api, 'o1');
    await admin.load();
    render(OrgPage, {
      props: {
        admin,
        locale: 'en-US',
        meId: 'u1',
        homeHref: '/',
        workspaceHref: (id: string) => `/w/${id}`,
        onSsoSignIn: () => Promise.resolve(),
      },
    });

    await waitFor(() => {
      expect(screen.getByTestId('org-usage')).toHaveTextContent('1 of 5');
    });

    // External member joins and a full reload runs -> OrgUsage refreshes member count.
    roster = [ADA, BEA];
    await admin.load();
    await waitFor(() => {
      expect(screen.getByTestId('org-usage')).toHaveTextContent('2 of 5');
    });
    expect(usageSpy).toHaveBeenCalledTimes(2);

    // Search failure on empty roster shows error without misleading empty-state text.
    roster = [];
    await admin.load();
    expect(await screen.findByTestId('org-members-empty')).toHaveTextContent(
      'No members in this organization.',
    );
    await admin.searchMembers('boom');
    expect(await screen.findByTestId('org-members-error')).toBeInTheDocument();
    expect(screen.queryByTestId('org-members-empty')).toBeNull();
  });

  it('refreshes usage on full reload for >50-member orgs without wiping calculator or EDU form inputs', async () => {
    const fiftyOne: OrgMember[] = Array.from({ length: 51 }, (_, index) => ({
      userId: `u${String(index + 1)}`,
      username: `member${String(index + 1)}`,
      displayName: `Member ${String(index + 1)}`,
      role: index === 0 ? 'admin' : 'member',
    }));
    let totalMembers = 51;
    const setRoleSpy = vi.fn<Organizations['setRole']>(() => Promise.resolve());
    const usageSpy = vi.fn<Organizations['usage']>(() =>
      Promise.resolve({ ...sampleUsage(totalMembers), tiers: cloneCatalog() }),
    );
    const api = {
      organization: () =>
        Promise.resolve({ id: 'o1', name: 'Acme', publicLinks: true, defaultWorkspaceId: 'w1' }),
      workspaces: () => Promise.resolve([]),
      members: () => Promise.resolve({ members: fiftyOne.slice(0, 50), nextCursor: 'c50' }),
      records: () => Promise.resolve([]),
      oidcProvider: () => Promise.resolve(undefined),
      oidcDomains: () => Promise.resolve([]),
      usage: usageSpy,
      quotePlan: (_id: string, req: PlanQuoteRequest) => Promise.resolve(quoteMemoryPlan(req)),
      requestEduVerification: () => Promise.resolve(),
      setRole: setRoleSpy,
      apiTokens: { list: () => Promise.resolve([]), revoke: () => Promise.resolve() },
    } as unknown as Organizations;

    const admin = new OrgAdmin(api, 'o1');
    await admin.load();
    render(OrgPage, {
      props: {
        admin,
        locale: 'en-US',
        meId: 'u1',
        homeHref: '/',
        workspaceHref: (id: string) => `/w/${id}`,
        onSsoSignIn: () => Promise.resolve(),
      },
    });

    await waitFor(() => {
      expect(screen.getByTestId('org-usage')).toHaveTextContent('51 of 5');
    });

    // User starts filling in EDU email and plan calculator.
    await fireEvent.input(screen.getByTestId('org-edu-email'), {
      target: { value: 'dean@snu.ac.kr' },
    });
    await fireEvent.change(screen.getByTestId('plan-calc-tier'), { target: { value: 'team' } });
    await fireEvent.change(screen.getByTestId('plan-calc-billing'), {
      target: { value: 'per_seat' },
    });
    await fireEvent.input(screen.getByTestId('plan-calc-seats'), { target: { value: '3' } });

    // External member joins (page 1 length stays 50!) and role change triggers full reload.
    totalMembers = 52;
    expect(await admin.setRole('u2', 'admin')).toBe(true);
    await waitFor(() => {
      expect(screen.getByTestId('org-usage')).toHaveTextContent('52 of 5');
    });
    expect(usageSpy).toHaveBeenCalledTimes(2);

    // User's in-progress inputs in OrgUsage and OrgPlanCalculator survive intact.
    expect(screen.getByTestId('org-edu-email')).toHaveValue('dean@snu.ac.kr');
    expect(screen.getByTestId('plan-calc-tier')).toHaveValue('team');
    expect(screen.getByTestId('plan-calc-billing')).toHaveValue('per_seat');
    expect(screen.getByTestId('plan-calc-seats')).toHaveValue('3');
  });
});

/** An organization `Acme` whose provider is `provider`, changed in place by `changeOrganization`. */
function policyApi(provider: OidcProvider | undefined): {
  api: Organizations;
  changeOrganization: ReturnType<typeof vi.fn<Organizations['changeOrganization']>>;
} {
  let organization: Organization = {
    id: 'o1',
    name: 'Acme',
    publicLinks: true,
    allowCopyOut: true,
    allowApiTokens: false,
    hideFormBadge: false,
    canHideFormBadge: false,
    defaultWorkspaceId: 'w1',
  };
  const changeOrganization = vi.fn<Organizations['changeOrganization']>((_, patch) => {
    if (patch.name === 'Taken') {
      return Promise.reject(new BackendError(409, { reason: 'workspace_name_taken' }));
    }
    organization = { ...organization, ...patch };
    return Promise.resolve(organization);
  });
  const api = {
    organization: () => Promise.resolve({ ...organization }),
    workspaces: () => Promise.resolve([]),
    members: () => Promise.resolve({ members: [ADA], nextCursor: null }),
    records: () => Promise.resolve([]),
    oidcProvider: () => Promise.resolve(provider),
    oidcDomains: () => Promise.resolve([]),
    apiTokens: { list: () => Promise.resolve([]) },
    changeOrganization,
  } as unknown as Organizations;
  return { api, changeOrganization };
}

const PROVIDER: OidcProvider = {
  issuer: 'https://id.example',
  clientId: 'fvoci',
  hasClientSecret: true,
  autoJoin: true,
  enabled: true,
  ssoRequired: false,
  canRequireSso: false,
  redirectUri: 'https://fvoci.example/oidc',
  createdAt: 1,
  updatedAt: 1,
  pending: null,
  former: null,
};

async function mountPolicy(
  provider: OidcProvider | undefined,
  renamedOrganization?: (orgId: string, name: string) => void,
) {
  const made = policyApi(provider);
  const admin = new OrgAdmin(made.api, 'o1', { report: vi.fn(), renamedOrganization });
  await admin.load();
  render(OrgPage, {
    props: {
      admin,
      locale: 'en-US',
      meId: 'u1',
      homeHref: '/',
      workspaceHref: (id: string) => `/w/${id}`,
      onSsoSignIn: () => Promise.resolve(),
    },
  });
  await screen.findByTestId('org-policy');
  return { admin, ...made };
}

describe('the policies of the organization', () => {
  it('shows no switch of API tokens where single sign-on is not set up, or not required', async () => {
    const { admin } = await mountPolicy(undefined);
    await screen.findByTestId('sso-set-up');
    expect(admin.ssoRequired).toBe(false);
    expect(screen.queryByTestId('org-allow-api-tokens')).toBeNull();
    cleanup();

    await mountPolicy(PROVIDER);
    await screen.findByLabelText(/issuer/i);
    expect(screen.queryByTestId('org-allow-api-tokens')).toBeNull();
  });

  it('shows the switch of API tokens while the organization takes its single sign-on alone', async () => {
    const { admin } = await mountPolicy({ ...PROVIDER, ssoRequired: true, canRequireSso: true });
    expect(await screen.findByTestId('org-allow-api-tokens')).not.toBeChecked();
    expect(admin.ssoRequired).toBe(true);
  });

  it('keeps a name being typed through a switch, and through its refusal', async () => {
    const { changeOrganization } = await mountPolicy(undefined);
    const field = screen.getByTestId('org-name');
    await fireEvent.input(field, { target: { value: 'Taken' } });
    await fireEvent.click(screen.getByTestId('org-public-links'));
    await waitFor(() => {
      expect(changeOrganization).toHaveBeenCalledWith('o1', { publicLinks: false });
    });
    await waitFor(() => {
      expect(screen.getByTestId('org-public-links')).not.toBeChecked();
    });
    expect(screen.getByTestId('org-name')).toHaveValue('Taken');

    await waitFor(() => {
      expect(screen.getByTestId('org-name-save')).toBeEnabled();
    });
    await fireEvent.click(screen.getByTestId('org-name-save'));
    expect(await screen.findByTestId('org-refusal')).toBeInTheDocument();
    expect(screen.getByTestId('org-name')).toHaveValue('Taken');
    expect(screen.getByTestId('org-name')).toHaveAttribute('autocomplete', 'off');
  });

  it('tells the app the name the organization was given', async () => {
    const renamed = vi.fn<(orgId: string, name: string) => void>();
    await mountPolicy(undefined, renamed);
    await fireEvent.input(screen.getByTestId('org-name'), { target: { value: '  Acme Labs ' } });
    await fireEvent.click(screen.getByTestId('org-name-save'));
    await waitFor(() => {
      expect(renamed).toHaveBeenCalledExactlyOnceWith('o1', 'Acme Labs');
    });
    expect(screen.getByTestId('org-name')).toHaveValue('Acme Labs');
  });

  it('opens passkey step-up and retries webhook creation when the server asks for passkey_step_up_required', async () => {
    vi.stubGlobal('PublicKeyCredential', () => undefined);
    Object.defineProperty(navigator, 'credentials', {
      configurable: true,
      value: { create: vi.fn(), get: vi.fn() },
    });
    try {
      const made = policyApi(undefined);
      let stepUpDone = false;
      const create = vi.fn(() => {
        if (!stepUpDone) {
          return Promise.reject(new BackendError(403, { reason: 'passkey_step_up_required' }));
        }
        return Promise.resolve({
          endpoint: {
            id: 'wh1',
            workspaceId: null,
            url: 'https://hooks.example.com/stepped',
            description: '',
            events: ['card.created'],
            payloadFormat: 'fvoci',
            enabled: true,
            disabledReason: null,
            failures: 0,
            createdAt: 0,
            updatedAt: 0,
            secretRotatedAt: 0,
          },
          secret: 'whsec_stepped',
        });
      });
      Object.assign(made.api, {
        webhooks: {
          list: () => Promise.resolve([]),
          create,
          change: vi.fn(),
          remove: vi.fn(),
          rotateSecret: vi.fn(),
          test: vi.fn(),
          deliveries: () => Promise.resolve([]),
          redeliver: vi.fn(),
        },
      });
      const stepUpWithPasskey = vi.fn(() => {
        stepUpDone = true;
        return Promise.resolve();
      });
      const admin = new OrgAdmin(made.api, 'o1', { report: vi.fn() });
      await admin.load();
      render(OrgPage, {
        props: {
          admin,
          locale: 'en-US',
          meId: 'u1',
          homeHref: '/',
          workspaceHref: (id: string) => `/w/${id}`,
          onSsoSignIn: () => Promise.resolve(),
          security: () =>
            Promise.resolve({
              stepUpState: () => Promise.resolve({ password: true, passkey: true }),
              stepUpWithPasskey,
              orgDeletion: () =>
                Promise.resolve({ orgId: 'o1', name: 'Acme', graceDays: 30, requirePasskey: true }),
              orgPasskeyPolicy: () => Promise.resolve({ required: true, canRequire: true }),
            } as never),
          confirmPassword: () => Promise.resolve(),
        },
      });

      await fireEvent.click(await screen.findByTestId('org-webhooks-open'));
      await fireEvent.click(await screen.findByTestId('org-webhook-add'));
      await fireEvent.input(screen.getByTestId('org-webhook-url'), {
        target: { value: 'https://hooks.example.com/stepped' },
      });
      await fireEvent.click(screen.getByTestId('org-webhook-submit'));

      const passkeyButton = await screen.findByTestId('step-up-passkey');
      expect(screen.queryByTestId('step-up-password')).toBeNull();
      await fireEvent.click(passkeyButton);

      await waitFor(() => {
        expect(stepUpWithPasskey).toHaveBeenCalledOnce();
        expect(create).toHaveBeenCalledTimes(2);
      });
      expect(await screen.findByTestId('org-webhook-secret-value')).toHaveValue('whsec_stepped');
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
