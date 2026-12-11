/**
 * The product statistics of `/admin` after a step-up: a refresh of the window shown that
 * the server refused for one is read again once the reader confirms, with no second press.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OperatorAdminPage from '$lib/features/operator-admin/OperatorAdminPage.svelte';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';

afterEach(cleanup);

describe('the product statistics after a step-up', () => {
  it('reads a refresh refused for a step-up again once the step-up is confirmed', async () => {
    const { world, readerId } = seedWorld(await loadTemplates());
    world.passwords.set(readerId, 'operator-pass-1234');
    world.passwordConfirmedAt.set(readerId, world.now());
    ensureSeedComplianceLogs(world, readerId);
    const api = new MemoryOperatorAdmin(world, readerId);
    const read = vi.spyOn(api, 'productStats');
    const store = new OperatorAdminStore(api);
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
    await screen.findByTestId('operator-stats-table');
    expect(read).toHaveBeenCalledTimes(1);

    // The step-up lapses: the refresh is refused for one, and the reader is asked.
    world.passwordConfirmedAt.set(readerId, world.now() - 60 * 60 * 1000);
    await fireEvent.click(screen.getByTestId('operator-stats-refresh'));
    await waitFor(() => {
      expect(store.stepUpModal).toBe(true);
    });

    world.passwordConfirmedAt.set(readerId, world.now());
    await store.afterStepUpConfirmed();
    await waitFor(() => {
      expect([read.mock.calls.length, store.plans.statsLoaded]).toEqual([3, true]);
    });
    expect(read).toHaveBeenLastCalledWith(30);
  });
});
