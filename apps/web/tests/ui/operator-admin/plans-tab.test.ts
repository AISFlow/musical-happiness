/**
 * The `/admin` tab of the plans: the form follows the plan it set (the alpha's TEAM is
 * the tier once the alpha is off), a reason is bounded as the server bounds it and its
 * refusal is told as what it is, and the plan says who set it last.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';

import OperatorAdminPage from '$lib/features/operator-admin/OperatorAdminPage.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type { OperatorAdminApi } from '$lib/state/compliance-types.ts';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { sharedOrgsOf } from '$lib/state/memory/privacy.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';

const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 25));

afterEach(async () => {
  cleanup();
  await settle();
  releaseOverlayEntries();
  void setLocale('en', { reload: false });
});

/** Opens the tab on the memory backend, or on what `wrap` makes of it. */
async function openTab(wrap: (api: OperatorAdminApi) => OperatorAdminApi = (api) => api) {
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
  await screen.findByTestId('operator-plans-org');
  return { readerId, orgId: org.id };
}

async function readPlan(orgId: string): Promise<void> {
  await fireEvent.input(screen.getByTestId('operator-plans-org'), { target: { value: orgId } });
  await fireEvent.click(screen.getByTestId('operator-plans-read'));
  await waitFor(() => {
    expect(screen.getByTestId('operator-plan-form')).toBeInTheDocument();
  });
}

async function save(reason: string): Promise<void> {
  await fireEvent.input(screen.getByTestId('operator-plan-reason'), { target: { value: reason } });
  await fireEvent.click(screen.getByTestId('operator-plan-save'));
}

describe('PlansTab', () => {
  it('keeps the TEAM the alpha set once the alpha is turned off', async () => {
    const { orgId } = await openTab();
    await readPlan(orgId);
    await fireEvent.click(screen.getByTestId('operator-plan-alpha'));
    await save('Alpha early adopter');
    await waitFor(() => {
      expect(screen.getByTestId('operator-plan-saved')).toBeInTheDocument();
    });

    await fireEvent.click(screen.getByTestId('operator-plan-alpha'));
    expect(screen.getByTestId('operator-plan-tier')).toHaveValue('team');
  });

  it('bounds the reason and tells a refused one as what it is', async () => {
    const { orgId } = await openTab((api) => {
      api.grantOrgEntitlements = () =>
        Promise.reject(
          new BackendError(400, {
            errors: [{ pointer: '/reason', reason: 'too_long' }],
          }),
        );
      return api;
    });
    await readPlan(orgId);
    expect(screen.getByTestId('operator-plan-reason')).toHaveAttribute('maxlength', '500');
    await save('a reason the server refuses');
    await waitFor(() => {
      expect(screen.getByTestId('operator-plan-problem')).toBeInTheDocument();
    });
    expect(screen.getByTestId('operator-plan-problem')).not.toHaveTextContent('Enter a reason');
  });

  it('says who set the plan, and drops the alert of an empty ID as one is typed', async () => {
    const { orgId, readerId } = await openTab();
    await fireEvent.click(screen.getByTestId('operator-plans-read'));
    expect(screen.getByTestId('operator-plans-problem')).toBeInTheDocument();
    await fireEvent.input(screen.getByTestId('operator-plans-org'), { target: { value: 'o' } });
    expect(screen.queryByTestId('operator-plans-problem')).not.toBeInTheDocument();

    await readPlan(orgId);
    await save('Trial');
    await waitFor(() => {
      expect(screen.getByTestId('operator-plan-last-set')).toHaveTextContent(readerId);
    });
  });

  it('supports per-seat billing and enforces Auto-Snap Pricing Invariant in PlanForm', async () => {
    const { orgId } = await openTab();
    await readPlan(orgId);

    // Switch to TEAM + per_seat(3) and save.
    await fireEvent.change(screen.getByTestId('operator-plan-tier'), { target: { value: 'team' } });
    await fireEvent.change(screen.getByTestId('operator-plan-billing-mode'), {
      target: { value: 'per_seat' },
    });
    await fireEvent.input(screen.getByTestId('operator-plan-licensed-seats'), {
      target: { value: '3' },
    });
    await save('3-seat pilot');
    await waitFor(() => {
      expect(screen.getByTestId('operator-plan-saved')).toBeInTheDocument();
    });
    expect(screen.getByTestId('operator-plan-billing-shown')).toHaveTextContent('3 seats');

    // Entering break-even seats (5 on TEAM) snaps back to flat immediately.
    await fireEvent.input(screen.getByTestId('operator-plan-licensed-seats'), {
      target: { value: '5' },
    });
    expect(screen.getByTestId('operator-plan-billing-mode')).toHaveValue('flat');
    expect(screen.getByTestId('operator-plan-auto-snap')).toHaveTextContent('5');
  });
});
