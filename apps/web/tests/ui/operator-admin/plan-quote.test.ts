/**
 * Operator plan quote & tier-flag UI tests (kept separate from `plans-tab.test.ts`).
 * Proves `PlanForm` / `PlansTab` consumes server-owned `quotePlan` and tier flags
 * (`supportsPerSeat`, `allowsAlphaEarlyAdopter`) with zero client-side shadow rules.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { Http } from '$lib/api/http.ts';
import { quoteOperatorPlan } from '$lib/api/operator-plan-quote.ts';
import OperatorAdminPage from '$lib/features/operator-admin/OperatorAdminPage.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type { OperatorAdminApi } from '$lib/state/compliance-types.ts';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { sharedOrgsOf } from '$lib/state/memory/privacy.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
import type { PlanQuoteRequest } from '$lib/state/plan-types.ts';

const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 25));

afterEach(async () => {
  cleanup();
  await settle();
  releaseOverlayEntries();
  vi.unstubAllGlobals();
  void setLocale('en', { reload: false });
});

async function openPlansTab(wrap: (api: OperatorAdminApi) => OperatorAdminApi) {
  const { world, readerId } = seedWorld(await loadTemplates());
  world.passwords.set(readerId, 'operator-pass-1234');
  world.passwordConfirmedAt.set(readerId, world.now());
  ensureSeedComplianceLogs(world, readerId);
  const store = new OperatorAdminStore(wrap(new MemoryOperatorAdmin(world, readerId)));
  await store.load();
  const [org] = sharedOrgsOf(world, readerId);
  if (!org) throw new Error('the seed has a shared organization');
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
  await fireEvent.click(screen.getByTestId('operator-tab-plans'));
  await fireEvent.input(await screen.findByTestId('operator-plans-org'), {
    target: { value: org.id },
  });
  await fireEvent.click(screen.getByTestId('operator-plans-read'));
  await waitFor(() => {
    expect(screen.getByTestId('operator-plan-form')).toBeInTheDocument();
  });
  return { orgId: org.id, store, world, readerId };
}

describe('Operator PlanForm server-owned quote and tier flags', () => {
  it('follows server quote auto-snap decisions rather than local break-even math', async () => {
    const quoteSpy = vi.fn<(request: PlanQuoteRequest) => void>();
    await openPlansTab((api) => {
      const origQuote = api.quotePlan?.bind(api);
      if (!origQuote) throw new Error('quotePlan missing on MemoryOperatorAdmin');
      api.quotePlan = (req) => {
        quoteSpy(req);
        if (req.tier === 'team' && req.billingMode === 'per_seat' && req.seats === 3) {
          // Return a server-decided snap at 3 seats (proving browser uses server result, not hardcoded 5).
          return origQuote(req).then((base) => ({
            ...base,
            billingMode: 'flat',
            licensedSeats: null,
            snappedToFlat: true,
            breakEvenSeats: 3,
          }));
        }
        return origQuote(req);
      };
      return api;
    });

    await fireEvent.change(screen.getByTestId('operator-plan-tier'), { target: { value: 'team' } });
    await fireEvent.change(screen.getByTestId('operator-plan-billing-mode'), {
      target: { value: 'per_seat' },
    });
    await fireEvent.input(screen.getByTestId('operator-plan-licensed-seats'), {
      target: { value: '3' },
    });

    await waitFor(() => {
      expect(screen.getByTestId('operator-plan-billing-mode')).toHaveValue('flat');
    });
    expect(screen.getByTestId('operator-plan-auto-snap')).toHaveTextContent('3');
    expect(quoteSpy).toHaveBeenCalledWith({ tier: 'team', billingMode: 'per_seat', seats: 3 });
  });

  it('honors server-owned supportsPerSeat and allowsAlphaEarlyAdopter flags on tier rows', async () => {
    await openPlansTab((api) => {
      const origEntitlements = api.orgEntitlements.bind(api);
      api.orgEntitlements = async (orgId) => {
        const view = await origEntitlements(orgId);
        // Flip server flags on `team` to prove PlanForm trusts server flags directly.
        return {
          ...view,
          tiers: view.tiers.map((row) =>
            row.tier === 'team'
              ? { ...row, supportsPerSeat: false, allowsAlphaEarlyAdopter: false }
              : row,
          ),
        };
      };
      return api;
    });

    await fireEvent.change(screen.getByTestId('operator-plan-tier'), { target: { value: 'team' } });
    expect(screen.getByTestId('operator-plan-billing-mode')).toBeDisabled();

    // Toggling alpha selects an eligible tier (edu_pro since team was flagged ineligible).
    await fireEvent.click(screen.getByTestId('operator-plan-alpha'));
    expect(screen.getByTestId('operator-plan-tier')).toHaveValue('edu_pro');
  });

  it('posts POST /api/v1/operator/plan-quote through quoteOperatorPlan adapter', async () => {
    const sent: { url: string; method: string; body: unknown }[] = [];
    vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
      sent.push({
        url,
        method: init.method ?? 'GET',
        body: typeof init.body === 'string' ? JSON.parse(init.body) : undefined,
      });
      return Promise.resolve(
        new Response(
          JSON.stringify({
            billingMode: 'flat',
            licensedSeats: null,
            snappedToFlat: true,
            breakEvenSeats: 5,
            entitlements: {},
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        ),
      );
    });

    const quoted = await quoteOperatorPlan(new Http(''), {
      tier: 'team',
      billingMode: 'per_seat',
      seats: 5,
    });
    expect(quoted.snappedToFlat).toBe(true);
    expect(quoted.billingMode).toBe('flat');
    expect(sent).toEqual([
      {
        url: '/api/v1/operator/plan-quote',
        method: 'POST',
        body: { tier: 'team', billingMode: 'per_seat', seats: 5 },
      },
    ]);
  });

  it('keeps quote failures separate from grant save errors, clears on input change, and rejects seats above i32::MAX', async () => {
    let failQuoteOnce = true;
    await openPlansTab((api) => {
      const origQuote = api.quotePlan?.bind(api);
      if (!origQuote) throw new Error('quotePlan missing on MemoryOperatorAdmin');
      api.quotePlan = (req) => {
        if (failQuoteOnce && req.seats === 2) {
          failQuoteOnce = false;
          return Promise.reject(new Error('quote service unreachable'));
        }
        return origQuote(req);
      };
      return api;
    });

    await fireEvent.change(screen.getByTestId('operator-plan-tier'), { target: { value: 'team' } });
    await fireEvent.change(screen.getByTestId('operator-plan-billing-mode'), {
      target: { value: 'per_seat' },
    });
    await fireEvent.input(screen.getByTestId('operator-plan-licensed-seats'), {
      target: { value: '2' },
    });

    expect(await screen.findByTestId('operator-plan-quote-problem')).toBeInTheDocument();
    expect(screen.queryByTestId('operator-plan-problem')).toBeNull();

    // Changing input clears quoteProblem immediately; > i32::MAX is rejected on save.
    await fireEvent.input(screen.getByTestId('operator-plan-licensed-seats'), {
      target: { value: '2147483648' },
    });
    expect(screen.queryByTestId('operator-plan-quote-problem')).toBeNull();
    await fireEvent.input(screen.getByTestId('operator-plan-reason'), {
      target: { value: 'overflow check' },
    });
    await fireEvent.click(screen.getByTestId('operator-plan-save'));
    expect(await screen.findByTestId('operator-plan-problem')).toHaveTextContent(/seat/i);
  });

  it('invalidates an in-flight quote when a grant saves so stale quotes cannot overwrite saved billing', async () => {
    let resolveStaleQuote!: () => void;
    await openPlansTab((api) => {
      const origQuote = api.quotePlan?.bind(api);
      if (!origQuote) throw new Error('quotePlan missing on MemoryOperatorAdmin');
      api.quotePlan = (req) => {
        if (req.seats === 3) {
          return new Promise((resolve) => {
            resolveStaleQuote = () => {
              resolve({
                billingMode: 'flat',
                licensedSeats: null,
                snappedToFlat: true,
                breakEvenSeats: 3,
                entitlements: {} as never,
              });
            };
          });
        }
        return origQuote(req);
      };
      return api;
    });

    await fireEvent.change(screen.getByTestId('operator-plan-tier'), { target: { value: 'team' } });
    await fireEvent.change(screen.getByTestId('operator-plan-billing-mode'), {
      target: { value: 'per_seat' },
    });
    await fireEvent.input(screen.getByTestId('operator-plan-licensed-seats'), {
      target: { value: '3' },
    });
    await fireEvent.input(screen.getByTestId('operator-plan-reason'), {
      target: { value: 'save before stale quote settles' },
    });
    await fireEvent.click(screen.getByTestId('operator-plan-save'));
    expect(await screen.findByTestId('operator-plan-saved')).toBeInTheDocument();
    expect(screen.getByTestId('operator-plan-billing-mode')).toHaveValue('per_seat');

    // Late quote from before save resolves -> must NOT flip saved billingMode to flat.
    resolveStaleQuote();
    await settle();
    expect(screen.getByTestId('operator-plan-billing-mode')).toHaveValue('per_seat');
    expect(screen.queryByTestId('operator-plan-auto-snap')).toBeNull();
  });

  it('re-requests the latest quote and applies Auto-Snap after step-up confirmation recovers an intercepted quote', async () => {
    const quoteSpy = vi.fn<(request: PlanQuoteRequest) => void>();
    const { store, world, readerId } = await openPlansTab((api) => {
      const origQuote = api.quotePlan?.bind(api);
      if (!origQuote) throw new Error('quotePlan missing on MemoryOperatorAdmin');
      api.quotePlan = (req) => {
        quoteSpy(req);
        return origQuote(req);
      };
      return api;
    });

    // Step-up lapses before quoting Team 5 seats.
    world.passwordConfirmedAt.set(readerId, world.now() - 60 * 60 * 1000);

    await fireEvent.change(screen.getByTestId('operator-plan-tier'), { target: { value: 'team' } });
    await fireEvent.change(screen.getByTestId('operator-plan-billing-mode'), {
      target: { value: 'per_seat' },
    });
    await fireEvent.input(screen.getByTestId('operator-plan-licensed-seats'), {
      target: { value: '5' },
    });

    await waitFor(() => {
      expect(store.stepUpModal).toBe(true);
    });
    expect(screen.getByTestId('operator-plan-billing-mode')).toHaveValue('per_seat');
    expect(screen.queryByTestId('operator-plan-quote-problem')).toBeNull();

    // Completing password confirmation advances stepUpRevision -> PlanForm re-quotes and snaps to flat.
    world.passwordConfirmedAt.set(readerId, world.now());
    await store.afterStepUpConfirmed();

    await waitFor(() => {
      expect(screen.getByTestId('operator-plan-billing-mode')).toHaveValue('flat');
    });
    expect(screen.getByTestId('operator-plan-auto-snap')).toHaveTextContent('5');
    expect(quoteSpy).toHaveBeenLastCalledWith({ tier: 'team', billingMode: 'per_seat', seats: 5 });
  });

  it('invalidates stale in-flight quote and re-quotes cleanly when toggling alphaEarlyAdopter switches tier', async () => {
    const quoteSpy = vi.fn<(request: PlanQuoteRequest) => void>();
    let resolveStaleTeamQuote!: () => void;
    await openPlansTab((api) => {
      const origEntitlements = api.orgEntitlements.bind(api);
      api.orgEntitlements = async (orgId) => {
        const view = await origEntitlements(orgId);
        // Make `team` ineligible for alpha so toggling alpha switches to `edu_pro` (per-seat capable).
        return {
          ...view,
          tiers: view.tiers.map((row) =>
            row.tier === 'team' ? { ...row, allowsAlphaEarlyAdopter: false } : row,
          ),
        };
      };
      const origQuote = api.quotePlan?.bind(api);
      if (!origQuote) throw new Error('quotePlan missing on MemoryOperatorAdmin');
      api.quotePlan = (req) => {
        quoteSpy(req);
        if (req.tier === 'team' && req.seats === 2) {
          return new Promise((resolve) => {
            resolveStaleTeamQuote = () => {
              void origQuote(req).then((base) => {
                resolve({
                  ...base,
                  billingMode: 'flat',
                  licensedSeats: null,
                  snappedToFlat: true,
                  breakEvenSeats: 2,
                });
              });
            };
          });
        }
        return origQuote(req);
      };
      return api;
    });

    await fireEvent.change(screen.getByTestId('operator-plan-tier'), { target: { value: 'team' } });
    await fireEvent.change(screen.getByTestId('operator-plan-billing-mode'), {
      target: { value: 'per_seat' },
    });
    await fireEvent.input(screen.getByTestId('operator-plan-licensed-seats'), {
      target: { value: '2' },
    });
    await waitFor(() => {
      expect(quoteSpy).toHaveBeenCalledWith({ tier: 'team', billingMode: 'per_seat', seats: 2 });
    });

    // Toggling alpha switches tier to `edu_pro`: must invalidate the pending `team` quote and re-quote `edu_pro`.
    await fireEvent.click(screen.getByTestId('operator-plan-alpha'));
    expect(screen.getByTestId('operator-plan-tier')).toHaveValue('edu_pro');
    await waitFor(() => {
      expect(quoteSpy).toHaveBeenCalledWith({ tier: 'edu_pro', billingMode: 'per_seat', seats: 2 });
    });

    // Late resolution of the superseded `team` quote must NOT snap `edu_pro` to flat.
    resolveStaleTeamQuote();
    await settle();
    expect(screen.getByTestId('operator-plan-billing-mode')).toHaveValue('per_seat');
    expect(screen.queryByTestId('operator-plan-auto-snap')).toBeNull();
  });
});
