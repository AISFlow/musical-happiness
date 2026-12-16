/**
 * Wave 24C UI tests:
 * - OrgUsage meters, timezone reset text, API-driven tier table, EDU self-service errors & success
 * - OrgPolicy hideFormBadge toggle visibility gated by `canHideFormBadge`
 * - FormApp "Powered by FVOCI" link (`rel="noopener"`, `referrerpolicy="no-referrer"`, hidden when `showBadge: false`)
 * - ConfirmEmailPage EDU confirmation mode (`?edu=1`)
 * - AuditList export button (success and 403 `plan_limit`)
 * - ProductStatsTab 30-day de-identified stats table and `k >= 5` suppression display
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AuditList from '$lib/components/audit/AuditList.svelte';
import ConfirmEmailPage from '$lib/features/account/ConfirmEmailPage.svelte';
import FormApp from '$lib/features/forms/FormApp.svelte';
import OperatorAdminPage from '$lib/features/operator-admin/OperatorAdminPage.svelte';
import OrgPage from '$lib/features/organization/OrgPage.svelte';
import OrgPolicy from '$lib/features/organization/OrgPolicy.svelte';
import OrgUsage from '$lib/features/organization/OrgUsage.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type { PublicForm, PublicForms } from '$lib/state/board-form-types.ts';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { computeMemoryMeters, quoteMemoryPlan } from '$lib/state/memory/plan-catalog.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';
import type { Organization, Organizations } from '$lib/state/organization.ts';
import type {
  EntitlementsView,
  OrgUsage as OrgUsageData,
  PlanQuoteRequest,
} from '$lib/state/plan-types.ts';
import { BackendError } from '$lib/state/problems.ts';

afterEach(() => {
  cleanup();
  releaseOverlayEntries();
  void setLocale('en', { reload: false });
});

const GiB = 1024 ** 3;
const MiB = 1024 ** 2;

const FREE_ENTS: EntitlementsView = {
  maxMembers: 3,
  maxStorageBytes: 2 * GiB,
  maxFileBytes: 50 * MiB,
  formSubmissionsPerMonth: 200,
  workspaceMailPerMonth: 300,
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

const EDU_PRO_ENTS: EntitlementsView = {
  maxMembers: null,
  maxStorageBytes: 300 * GiB,
  maxFileBytes: 5 * GiB,
  formSubmissionsPerMonth: 10_000,
  workspaceMailPerMonth: 10_000,
  canRequireSso: false,
  maxApiTokensPerMember: 10,
  maxOrgWebhooks: 10,
  canHideFormBadge: true,
  canExportAuditLog: true,
  trashRetentionDays: 180,
  canUseByokEmbeddings: true,
  canUseHostedEmbeddings: true,
  canEnforcePrivateEmbeddings: false,
  canUseHwpRag: true,
  canEditHwpStudio: true,
  canIngestDoiArxiv: true,
  canUseFsrs: true,
  canSealRevisions: true,
  canUseBoardAutomations: true,
  canUseOrgWebhooks: true,
  canManageEnterprisePolicies: false,
};

const TEAM_ENTS: EntitlementsView = {
  maxMembers: null,
  maxStorageBytes: 250 * GiB,
  maxFileBytes: 5 * GiB,
  formSubmissionsPerMonth: 12_500,
  workspaceMailPerMonth: 12_500,
  canRequireSso: false,
  maxApiTokensPerMember: 10,
  maxOrgWebhooks: 10,
  canHideFormBadge: true,
  canExportAuditLog: false,
  trashRetentionDays: 90,
  canUseByokEmbeddings: true,
  canUseHostedEmbeddings: true,
  canEnforcePrivateEmbeddings: false,
  canUseHwpRag: true,
  canEditHwpStudio: false,
  canIngestDoiArxiv: true,
  canUseFsrs: true,
  canSealRevisions: false,
  canUseBoardAutomations: true,
  canUseOrgWebhooks: true,
  canManageEnterprisePolicies: false,
};

const TEAM_PRO_ENTS: EntitlementsView = {
  maxMembers: null,
  maxStorageBytes: 1024 * GiB,
  maxFileBytes: 10 * GiB,
  formSubmissionsPerMonth: 40_000,
  workspaceMailPerMonth: 40_000,
  canRequireSso: true,
  maxApiTokensPerMember: 25,
  maxOrgWebhooks: 25,
  canHideFormBadge: true,
  canExportAuditLog: true,
  trashRetentionDays: 365,
  canUseByokEmbeddings: true,
  canUseHostedEmbeddings: true,
  canEnforcePrivateEmbeddings: true,
  canUseHwpRag: true,
  canEditHwpStudio: true,
  canIngestDoiArxiv: true,
  canUseFsrs: true,
  canSealRevisions: true,
  canUseBoardAutomations: true,
  canUseOrgWebhooks: true,
  canManageEnterprisePolicies: false,
};

const SAMPLE_METERS_INPUT = {
  members: 2,
  storageBytes: 512 * MiB,
  formSubmissions: 40,
  workspaceMail: 20,
};

const SAMPLE_USAGE: OrgUsageData = {
  enforced: true,
  tier: 'free',
  billingMode: 'flat',
  licensedSeats: null,
  entitlements: FREE_ENTS,
  usage: SAMPLE_METERS_INPUT,
  meters: computeMemoryMeters(FREE_ENTS, SAMPLE_METERS_INPUT),
  period: '2026-12',
  resetsAt: Date.UTC(2027, 0, 1),
  tiers: [
    {
      tier: 'free',
      entitlements: FREE_ENTS,
      supportsPerSeat: false,
      allowsAlphaEarlyAdopter: false,
      perSeatBreakEvenSeats: null,
      perSeatStorageBytes: null,
      perSeatMailPerMonth: null,
      perSeatFormsPerMonth: null,
    },
    {
      tier: 'edu_pro',
      entitlements: EDU_PRO_ENTS,
      supportsPerSeat: true,
      allowsAlphaEarlyAdopter: true,
      perSeatBreakEvenSeats: 7,
      perSeatStorageBytes: 40 * GiB,
      perSeatMailPerMonth: 1_500,
      perSeatFormsPerMonth: 1_500,
    },
    {
      tier: 'team',
      entitlements: TEAM_ENTS,
      supportsPerSeat: true,
      allowsAlphaEarlyAdopter: true,
      perSeatBreakEvenSeats: 5,
      perSeatStorageBytes: 50 * GiB,
      perSeatMailPerMonth: 2_500,
      perSeatFormsPerMonth: 2_500,
    },
    {
      tier: 'team_pro',
      entitlements: TEAM_PRO_ENTS,
      supportsPerSeat: true,
      allowsAlphaEarlyAdopter: true,
      perSeatBreakEvenSeats: 6,
      perSeatStorageBytes: 120 * GiB,
      perSeatMailPerMonth: 6_000,
      perSeatFormsPerMonth: 6_000,
    },
  ],
  canRequestEdu: true,
  eduVerifiedAt: null,
  eduStatus: 'requestable',
};

const sampleQuote = (request: PlanQuoteRequest) => Promise.resolve(quoteMemoryPlan(request));

describe('OrgUsage meters, API tier table, and EDU self-service', () => {
  it('renders progress meters, API tier rows, and EDU verification flow', async () => {
    const requestEdu = vi
      .fn<(email: string) => Promise<void>>()
      .mockRejectedValueOnce(new BackendError(403, { reason: 'email_unverified' }))
      .mockRejectedValueOnce(new BackendError(409, { reason: 'edu_limit_reached' }))
      .mockResolvedValueOnce(undefined);

    render(OrgUsage, { props: { read: () => Promise.resolve(SAMPLE_USAGE), requestEdu } });

    await waitFor(() => {
      expect(screen.getByTestId('org-usage-meter-members')).toHaveTextContent('2 of 3');
    });
    expect(screen.getByTestId('org-usage-meter-forms')).toHaveTextContent('40 of 200');
    expect(screen.getByTestId('org-usage-meter-mail')).toHaveTextContent('20 of 300');
    expect(screen.getByTestId('org-usage-tiers')).toHaveTextContent('Free');
    expect(screen.getByTestId('org-usage-tiers')).toHaveTextContent('Team');
    expect(screen.getByTestId('org-usage-tiers')).toHaveTextContent('12,500');

    // Unverified account email error
    await fireEvent.input(screen.getByTestId('org-edu-email'), {
      target: { value: 'alice@snu.ac.kr' },
    });
    await fireEvent.click(screen.getByTestId('org-edu-submit'));
    expect(await screen.findByTestId('org-edu-problem')).toHaveTextContent(/Verify your own/);

    // Anti-Sybil cap error
    await fireEvent.click(screen.getByTestId('org-edu-submit'));
    expect(await screen.findByTestId('org-edu-problem')).toHaveTextContent(
      /limit has been reached/,
    );

    // Success
    await fireEvent.click(screen.getByTestId('org-edu-submit'));
    expect(await screen.findByTestId('org-edu-sent')).toHaveTextContent(/Verification link sent/);
    expect(requestEdu).toHaveBeenCalledTimes(3);
  });

  it('renders server-owned eduStatus states without recomputing from tier or eduVerifiedAt', async () => {
    const historicalTs = Date.UTC(2026, 10, 1);

    // Requestable on free with historical eduVerifiedAt: hides EDU badge, shows form.
    render(OrgUsage, {
      props: {
        read: () =>
          Promise.resolve({
            ...SAMPLE_USAGE,
            tier: 'free',
            eduVerifiedAt: historicalTs,
            eduStatus: 'requestable',
          }),
        quote: sampleQuote,
        requestEdu: () => Promise.resolve(),
      },
    });
    await waitFor(() => {
      expect(screen.getByTestId('org-usage-tier')).toHaveTextContent('Plan: Free');
    });
    expect(screen.queryByTestId('org-edu-verified')).toBeNull();
    expect(screen.queryByTestId('org-edu-pending')).toBeNull();
    expect(screen.getByTestId('org-edu-form')).toBeInTheDocument();
    cleanup();

    // Pending EDU request on free: shows pending notice alongside form.
    render(OrgUsage, {
      props: {
        read: () =>
          Promise.resolve({
            ...SAMPLE_USAGE,
            tier: 'free',
            eduStatus: 'pending',
          }),
        quote: sampleQuote,
        requestEdu: () => Promise.resolve(),
      },
    });
    expect(await screen.findByTestId('org-edu-pending')).toBeInTheDocument();
    expect(screen.getByTestId('org-edu-form')).toBeInTheDocument();
    cleanup();

    // None on team with historical eduVerifiedAt: hides both badge and form.
    render(OrgUsage, {
      props: {
        read: () =>
          Promise.resolve({
            ...SAMPLE_USAGE,
            tier: 'team',
            entitlements: TEAM_ENTS,
            canRequestEdu: false,
            eduVerifiedAt: historicalTs,
            eduStatus: 'none',
          }),
        quote: sampleQuote,
        requestEdu: () => Promise.resolve(),
      },
    });
    await waitFor(() => {
      expect(screen.getByTestId('org-usage-tier')).toHaveTextContent('Plan: Team');
    });
    expect(screen.queryByTestId('org-edu-verified')).toBeNull();
    expect(screen.queryByTestId('org-edu-form')).toBeNull();
    cleanup();

    // Verified EDU status: displays EDU verified timestamp.
    render(OrgUsage, {
      props: {
        read: () =>
          Promise.resolve({
            ...SAMPLE_USAGE,
            tier: 'edu',
            canRequestEdu: false,
            eduVerifiedAt: historicalTs,
            eduStatus: 'verified',
          }),
        quote: sampleQuote,
        requestEdu: () => Promise.resolve(),
      },
    });
    expect(await screen.findByTestId('org-edu-verified')).toBeInTheDocument();
  });

  it('renders server-computed forms meter inside form_grace as near (not over/destructive)', async () => {
    const inGraceUsage = { ...SAMPLE_METERS_INPUT, formSubmissions: 210 };
    render(OrgUsage, {
      props: {
        read: () =>
          Promise.resolve({
            ...SAMPLE_USAGE,
            usage: inGraceUsage,
            meters: computeMemoryMeters(FREE_ENTS, inGraceUsage),
          }),
        quote: sampleQuote,
      },
    });
    const formsMeter = await screen.findByTestId('org-usage-meter-forms');
    expect(formsMeter).toHaveTextContent('210 of 200');
    expect(formsMeter).toHaveAttribute('data-state', 'near');
    const stateLabel = screen.getByTestId('org-usage-meter-forms-state');
    expect(stateLabel).toHaveTextContent('Near limit');
    expect(stateLabel.className).toContain('meter-state-near');
    const bar = screen.getByTestId('org-usage-meter-forms-bar');
    expect(bar).toHaveAttribute('data-state', 'near');
    expect(bar.className).toContain('meter-bar-near');
    expect(bar.className).not.toContain('bg-destructive');
    expect(bar.parentElement).toHaveAttribute('aria-valuetext', '210 of 200 (Near limit)');
    cleanup();

    // At cap + form_grace (220): server reports over -> destructive bar and visible status text.
    const overUsage = { ...SAMPLE_METERS_INPUT, formSubmissions: 220 };
    render(OrgUsage, {
      props: {
        read: () =>
          Promise.resolve({
            ...SAMPLE_USAGE,
            usage: overUsage,
            meters: computeMemoryMeters(FREE_ENTS, overUsage),
          }),
        quote: sampleQuote,
      },
    });
    const overBar = await screen.findByTestId('org-usage-meter-forms-bar');
    expect(overBar).toHaveAttribute('data-state', 'over');
    expect(overBar.className).toContain('bg-destructive');
    expect(screen.getByTestId('org-usage-meter-forms-state')).toHaveTextContent('At limit');
    expect(overBar.parentElement).toHaveAttribute('aria-valuetext', '220 of 200 (At limit)');
  });

  it('delegates pool previews and Auto-Snap to the server quote endpoint in OrgPlanCalculator', async () => {
    const quoteSpy = vi.fn(sampleQuote);
    render(OrgUsage, {
      props: {
        read: () => Promise.resolve(SAMPLE_USAGE),
        quote: quoteSpy,
        requestEdu: () => Promise.resolve(),
      },
    });
    await screen.findByTestId('org-plan-calculator');

    // TEAM per_seat(3) quotes via server and displays 7,500 forms/mail.
    await fireEvent.change(screen.getByTestId('plan-calc-tier'), { target: { value: 'team' } });
    await fireEvent.change(screen.getByTestId('plan-calc-billing'), {
      target: { value: 'per_seat' },
    });
    // Blank or zero seat counts in per_seat mode show a validation error instead of quoting.
    await fireEvent.input(screen.getByTestId('plan-calc-seats'), { target: { value: '' } });
    expect(screen.getByTestId('plan-calc-billing')).toHaveValue('per_seat');
    expect(screen.getByTestId('plan-calc-seats')).toHaveAttribute('aria-invalid', 'true');
    expect(screen.getByTestId('plan-calc-seats-error')).toBeInTheDocument();
    expect(screen.queryByTestId('plan-calc-preview')).toBeNull();

    await fireEvent.input(screen.getByTestId('plan-calc-seats'), { target: { value: '0' } });
    expect(screen.getByTestId('plan-calc-billing')).toHaveValue('per_seat');
    expect(screen.getByTestId('plan-calc-seats-error')).toBeInTheDocument();
    expect(screen.queryByTestId('plan-calc-preview')).toBeNull();

    await fireEvent.input(screen.getByTestId('plan-calc-seats'), { target: { value: '3' } });
    expect(screen.queryByTestId('plan-calc-seats-error')).toBeNull();
    expect(await screen.findByTestId('plan-calc-preview')).toHaveTextContent('7,500');
    expect(screen.queryByTestId('plan-calc-auto-snap')).toBeNull();
    expect(quoteSpy).toHaveBeenCalledWith({ tier: 'team', billingMode: 'per_seat', seats: 3 });

    // TEAM >= 5 snaps to flat automatically via server quote.
    await fireEvent.input(screen.getByTestId('plan-calc-seats'), { target: { value: '5' } });
    await waitFor(() => {
      expect(screen.getByTestId('plan-calc-billing')).toHaveValue('flat');
    });
    expect(screen.getByTestId('plan-calc-auto-snap')).toHaveTextContent('5');

    // EDU_PRO >= 7 snaps to flat automatically.
    await fireEvent.change(screen.getByTestId('plan-calc-tier'), { target: { value: 'edu_pro' } });
    await fireEvent.change(screen.getByTestId('plan-calc-billing'), {
      target: { value: 'per_seat' },
    });
    await fireEvent.input(screen.getByTestId('plan-calc-seats'), { target: { value: '7' } });
    await waitFor(() => {
      expect(screen.getByTestId('plan-calc-billing')).toHaveValue('flat');
    });
    expect(screen.getByTestId('plan-calc-auto-snap')).toHaveTextContent('7');

    // Quote failure surfaces a retryable error instead of silently swallowing it.
    quoteSpy.mockRejectedValueOnce(new BackendError(500));
    await fireEvent.change(screen.getByTestId('plan-calc-tier'), { target: { value: 'team_pro' } });
    expect(await screen.findByTestId('plan-calc-error')).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() => {
      expect(screen.queryByTestId('plan-calc-error')).toBeNull();
      expect(screen.getByTestId('plan-calc-preview')).toBeInTheDocument();
    });

    // Seats above i32::MAX show invalid-seats message without firing a server quote.
    await fireEvent.change(screen.getByTestId('plan-calc-billing'), {
      target: { value: 'per_seat' },
    });
    const callsBeforeOverflow = quoteSpy.mock.calls.length;
    await fireEvent.input(screen.getByTestId('plan-calc-seats'), {
      target: { value: '2147483648' },
    });
    expect(screen.getByTestId('plan-calc-seats-error')).toBeInTheDocument();
    expect(screen.queryByTestId('plan-calc-preview')).toBeNull();
    expect(quoteSpy.mock.calls.length).toBe(callsBeforeOverflow);
  });

  it('clears previous-tier preview immediately while a new tier quote is in flight', async () => {
    let resolvePending!: () => void;
    const pendingQuote = vi.fn((request: PlanQuoteRequest) => {
      if (request.tier === 'team_pro') {
        return new Promise<ReturnType<typeof quoteMemoryPlan>>((resolve) => {
          resolvePending = () => {
            resolve(quoteMemoryPlan(request));
          };
        });
      }
      return Promise.resolve(quoteMemoryPlan(request));
    });

    render(OrgUsage, {
      props: {
        read: () => Promise.resolve(SAMPLE_USAGE),
        quote: pendingQuote,
      },
    });
    expect(await screen.findByTestId('plan-calc-preview')).toHaveTextContent('Free');

    await fireEvent.change(screen.getByTestId('plan-calc-tier'), {
      target: { value: 'team_pro' },
    });
    // While the team_pro quote is pending, stale Free pools must NOT render under Team Pro.
    expect(screen.queryByTestId('plan-calc-preview')).toBeNull();

    resolvePending();
    expect(await screen.findByTestId('plan-calc-preview')).toHaveTextContent('Team Pro');
  });
});

describe('OrgPolicy hideFormBadge capability gate', () => {
  it('shows the hideFormBadge toggle only when canHideFormBadge is true', async () => {
    const makeAdmin = async (canHideFormBadge: boolean) => {
      let org: Organization = {
        id: 'o1',
        name: 'Acme',
        publicLinks: true,
        allowCopyOut: true,
        allowApiTokens: false,
        hideFormBadge: false,
        canHideFormBadge,
        defaultWorkspaceId: 'w1',
      };
      const api = {
        organization: () => Promise.resolve({ ...org }),
        workspaces: () => Promise.resolve([]),
        members: () => Promise.resolve({ members: [], nextCursor: null }),
        records: () => Promise.resolve([]),
        changeOrganization: (_id: string, patch: Partial<Organization>) => {
          org = { ...org, ...patch };
          return Promise.resolve({ ...org });
        },
      } as unknown as Organizations;
      const admin = new OrgAdmin(api, 'o1');
      await admin.load();
      return admin;
    };

    const freeAdmin = await makeAdmin(false);
    render(OrgPolicy, { props: { admin: freeAdmin } });
    expect(screen.queryByTestId('org-hide-form-badge')).toBeNull();
    cleanup();

    const teamAdmin = await makeAdmin(true);
    render(OrgPolicy, { props: { admin: teamAdmin } });
    const toggle = screen.getByTestId('org-hide-form-badge');
    expect(toggle).toHaveAttribute('aria-checked', 'false');
    await fireEvent.click(toggle);
    await waitFor(() => {
      expect(screen.getByTestId('org-hide-form-badge')).toHaveAttribute('aria-checked', 'true');
    });
  });
});

describe('FormApp Powered by FVOCI badge', () => {
  const baseForm: PublicForm = {
    title: 'Feedback',
    description: '',
    titleFieldLabel: 'Title',
    submitLabel: '',
    thankYouMessage: '',
    consentRequired: false,
    consentText: '',
    fields: [],
    showBadge: true,
    badgeUrl: 'https://fvoci.com/',
  };

  it('renders plain no-referrer link when showBadge is true and hides it when false', async () => {
    const forms: PublicForms = {
      read: () => Promise.resolve(baseForm),
      submit: () => Promise.resolve({ thankYouMessage: '' }),
    };
    render(FormApp, { props: { forms: Promise.resolve(forms), token: 'secret-tok' } });
    const link = await screen.findByTestId('form-powered-by');
    expect(link).toHaveAttribute('href', 'https://fvoci.com/');
    expect(link).toHaveAttribute('rel', 'noopener');
    expect(link).toHaveAttribute('referrerpolicy', 'no-referrer');
    expect(link).toHaveTextContent('Powered by FVOCI');

    cleanup();
    const hiddenForms: PublicForms = {
      read: () => Promise.resolve({ ...baseForm, showBadge: false, badgeUrl: undefined }),
      submit: () => Promise.resolve({ thankYouMessage: '' }),
    };
    render(FormApp, { props: { forms: Promise.resolve(hiddenForms), token: 'secret-tok' } });
    await screen.findByRole('heading', { name: 'Feedback' });
    expect(screen.queryByTestId('form-powered-by')).toBeNull();
  });
});

describe('ConfirmEmailPage EDU mode and AuditList export button', () => {
  it('completes EDU verification on click and surfaces EDU errors', async () => {
    const confirm = vi
      .fn<(token: string) => Promise<void>>()
      .mockRejectedValueOnce(new BackendError(409, { reason: 'edu_limit_reached' }));
    render(ConfirmEmailPage, {
      props: { token: 'edu-tok', mode: 'edu', confirm, homeHref: '/' },
    });
    expect(screen.getByRole('heading', { name: 'Verify Education plan' })).toBeInTheDocument();
    await fireEvent.click(screen.getByTestId('confirm-email-submit'));
    expect(await screen.findByRole('alert')).toHaveTextContent(/limit has been reached/);

    cleanup();
    const okConfirm = vi.fn(() => Promise.resolve());
    render(ConfirmEmailPage, {
      props: { token: 'edu-tok-2', mode: 'edu', confirm: okConfirm, homeHref: '/' },
    });
    await fireEvent.click(screen.getByTestId('confirm-email-submit'));
    expect(await screen.findByTestId('confirm-email-done')).toHaveTextContent(
      /Education verification complete/,
    );
  });

  it('exports audit log and reports plan_limit outcome', async () => {
    const onExport = vi
      .fn<() => Promise<'ok' | 'plan_limit' | 'failed'>>()
      .mockResolvedValueOnce('plan_limit')
      .mockResolvedValueOnce('ok');
    render(AuditList, { props: { records: [], locale: 'en-US', onExport } });
    await fireEvent.click(screen.getByTestId('org-audit-export'));
    expect(await screen.findByTestId('org-audit-export-problem')).toHaveTextContent(
      /not included in this organization's plan/,
    );
    await fireEvent.click(screen.getByTestId('org-audit-export'));
    await waitFor(() => {
      expect(screen.queryByTestId('org-audit-export-problem')).toBeNull();
    });
    expect(onExport).toHaveBeenCalledTimes(2);
  });

  it('gates AuditList export by canExportAuditLog and keeps export when reload fails', async () => {
    const makeOrgApi = (usageData: OrgUsageData, failReload = false) => {
      let recordReads = 0;
      const org: Organization = {
        id: 'o1',
        name: 'Acme',
        publicLinks: true,
        allowCopyOut: true,
        allowApiTokens: false,
        hideFormBadge: false,
        canHideFormBadge: usageData.entitlements.canHideFormBadge,
        defaultWorkspaceId: 'w1',
      };
      const exportAudit = vi.fn(() =>
        Promise.resolve({ bytes: new Blob(['{}\n']), name: 'audit-log-2026-12-06.jsonl' }),
      );
      const api = {
        organization: () => Promise.resolve(org),
        workspaces: () => Promise.resolve([]),
        members: () => Promise.resolve({ members: [], nextCursor: null }),
        records: () => {
          recordReads += 1;
          if (failReload && recordReads > 1) return Promise.reject(new BackendError(500));
          return Promise.resolve([]);
        },
        oidcProvider: () => Promise.resolve(undefined),
        usage: () => Promise.resolve(usageData),
        quotePlan: (_id: string, req: PlanQuoteRequest) => sampleQuote(req),
        exportAudit,
      } as unknown as Organizations;
      return { api, exportAudit };
    };

    // On FREE (`canExportAuditLog: false`), OrgPage hides the export button.
    const freeAdmin = new OrgAdmin(makeOrgApi(SAMPLE_USAGE).api, 'o1');
    await freeAdmin.load();
    render(OrgPage, {
      props: {
        admin: freeAdmin,
        locale: 'en-US',
        meId: 'u1',
        homeHref: '/',
        workspaceHref: (id: string) => `/w/${id}`,
        onSsoSignIn: () => Promise.resolve(),
      },
    });
    await screen.findByTestId('org-usage-tier');
    expect(screen.queryByTestId('org-audit-export')).toBeNull();
    cleanup();

    // On TEAM_PRO (`canExportAuditLog: true`), OrgAdmin returns the download before reload,
    // and reloadRecords() marks a failed read of the records stale, the export kept.
    const teamProUsage: OrgUsageData = {
      ...SAMPLE_USAGE,
      tier: 'team_pro',
      entitlements: TEAM_PRO_ENTS,
      canRequestEdu: false,
    };
    const { api: teamApi, exportAudit } = makeOrgApi(teamProUsage, true);
    const teamAdmin = new OrgAdmin(teamApi, 'o1');
    await teamAdmin.load();
    await teamAdmin.usage();
    expect(teamAdmin.canExportAuditLog).toBe(true);
    const downloaded = await teamAdmin.exportAudit();
    expect(downloaded.name).toBe('audit-log-2026-12-06.jsonl');
    expect(exportAudit).toHaveBeenCalledOnce();
    await teamAdmin.reloadRecords();
    expect([teamAdmin.recordsStale, teamAdmin.status]).toEqual([true, 'ready']);
  });
});

describe('/admin ProductStatsTab', () => {
  it('loads 30-day de-identified stats and renders k < 5 suppression', async () => {
    const { world, readerId } = seedWorld(await loadTemplates());
    world.passwords.set(readerId, 'operator-pass-1234');
    world.passwordConfirmedAt.set(readerId, world.now());
    ensureSeedComplianceLogs(world, readerId);
    const store = new OperatorAdminStore(new MemoryOperatorAdmin(world, readerId));
    await store.load();
    render(OperatorAdminPage, {
      props: {
        store,
        username: 'hana',
        hasPassword: true,
        locale: 'en',
        timeZone: 'UTC',
        homeHref: '/',
        onGoHome: () => undefined,
        onConfirmPassword: () => Promise.resolve(),
      },
    });
    await fireEvent.click(screen.getByTestId('operator-tab-stats'));
    expect(await screen.findByTestId('operator-stats-tab')).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getAllByTestId('operator-stats-suppressed').length).toBeGreaterThan(0);
    });
    expect(screen.getByTestId('operator-stats-table')).toHaveTextContent('— (Suppressed)');
  });
});
