/**
 * Component tests for operator organization purge (`operatorPurgeOrganization`)
 * and instance administrator grant/revocation (`setUserAdmin`).
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { Http } from '$lib/api/http.ts';
import { ServerOperatorAdmin } from '$lib/api/operator.ts';
import DestructionsTab from '$lib/features/operator-admin/DestructionsTab.svelte';
import OperatorAdminPage from '$lib/features/operator-admin/OperatorAdminPage.svelte';
import SubjectActionPanel from '$lib/features/operator-admin/SubjectActionPanel.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import { BackendError, isBackendError, type OperatorAdminApi } from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { MEMORY_SHARED_ORG_ID } from '$lib/state/memory/spaces.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';

afterEach(() => {
  cleanup();
  releaseOverlayEntries();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  void setLocale('en', { reload: false });
});

async function setupOperator() {
  const { world, readerId } = seedWorld(await loadTemplates());
  world.passwords.set(readerId, 'operator-pass-1234');
  world.passwordConfirmedAt.set(readerId, world.now());
  ensureSeedComplianceLogs(world, readerId);
  const api = new MemoryOperatorAdmin(world, readerId);
  const store = new OperatorAdminStore(api);
  await store.load();
  const otherId = [...world.users.keys()].find((id) => id !== readerId);
  if (!otherId) throw new Error('expected second user');
  return { world, readerId, otherId, api, store };
}

describe('operatorPurgeOrganization in DestructionsTab', () => {
  it('requires matching ID confirmation and reason, handles 404 keeping inputs, and purges a pending org', async () => {
    const { world, api, store } = await setupOperator();
    await store.loadDestructions({ reset: true });
    const purgeSpy = vi.spyOn(api, 'purgeOrganization');
    const pendingId = 'org-pending-1';
    world.pendingOrgDeletions.add(pendingId);

    render(DestructionsTab, {
      props: { store, locale: 'en', timeZone: 'UTC' },
    });

    const idInput = screen.getByTestId('operator-purge-org-id');
    const confirmInput = screen.getByTestId('operator-purge-org-confirm-id');
    const reasonInput = screen.getByTestId<HTMLInputElement>('operator-purge-org-reason');
    const submit = screen.getByTestId('operator-purge-org-submit');

    expect(reasonInput.maxLength).toBe(500);
    expect(submit).toBeDisabled();

    // Non-matching confirmation ID keeps submit disabled.
    await fireEvent.input(idInput, { target: { value: 'org-not-pending' } });
    await fireEvent.input(confirmInput, { target: { value: 'org-other' } });
    await fireEvent.input(reasonInput, { target: { value: 'Ticket #42' } });
    expect(submit).toBeDisabled();

    // Matching ID and reason enable submit; 404 keeps typed ID and reason.
    await fireEvent.input(confirmInput, { target: { value: 'org-not-pending' } });
    expect(submit).toBeEnabled();
    await fireEvent.click(submit);

    await waitFor(() => {
      expect(screen.getByTestId('operator-purge-org-problem')).toHaveTextContent(
        'No organization with ID org-not-pending is waiting to be deleted.',
      );
    });
    expect(idInput).toHaveValue('org-not-pending');
    expect(confirmInput).toHaveValue('org-not-pending');
    expect(reasonInput).toHaveValue('Ticket #42');

    // Purging a pending org succeeds, clears inputs, and appends to the destruction register.
    await fireEvent.input(idInput, { target: { value: pendingId } });
    await fireEvent.input(confirmInput, { target: { value: pendingId } });
    await fireEvent.click(submit);

    await waitFor(() => {
      expect(screen.getByTestId('operator-purge-org-status')).toHaveTextContent(
        `Organization ${pendingId} was permanently removed`,
      );
    });
    expect(purgeSpy).toHaveBeenCalledWith(pendingId, 'Ticket #42');
    expect(idInput).toHaveValue('');
    expect(confirmInput).toHaveValue('');
    expect(reasonInput).toHaveValue('');
    expect(store.destructionEntries.some((entry) => entry.kind === 'org_purged_operator')).toBe(
      true,
    );
  });

  it('opens step-up modal and keeps inputs when step-up expired', async () => {
    const { world, readerId, store } = await setupOperator();
    world.pendingOrgDeletions.add('org-stepup-1');
    world.passwordConfirmedAt.delete(readerId);

    render(DestructionsTab, {
      props: { store, locale: 'en', timeZone: 'UTC' },
    });

    await fireEvent.input(screen.getByTestId('operator-purge-org-id'), {
      target: { value: 'org-stepup-1' },
    });
    await fireEvent.input(screen.getByTestId('operator-purge-org-confirm-id'), {
      target: { value: 'org-stepup-1' },
    });
    await fireEvent.input(screen.getByTestId('operator-purge-org-reason'), {
      target: { value: 'Emergency purge' },
    });
    await fireEvent.click(screen.getByTestId('operator-purge-org-submit'));

    await waitFor(() => {
      expect(store.stepUpModal).toBe(true);
    });
    expect(screen.getByTestId('operator-purge-org-id')).toHaveValue('org-stepup-1');
    expect(screen.getByTestId('operator-purge-org-reason')).toHaveValue('Emergency purge');
  });

  it('removes the purged seeded organization workspaces and memberships so it can no longer be opened', async () => {
    const { world, readerId, store } = await setupOperator();
    const backend = new MemoryBackend(world, readerId);
    const sharedOrgId = world.workspace.orgId ?? MEMORY_SHARED_ORG_ID;
    const sharedWorkspaceId = world.workspace.id;
    world.pendingOrgDeletions.add(sharedOrgId);

    // Before purge, the shared workspace is listed and opens cleanly.
    expect((await backend.workspaces()).some((w) => w.id === sharedWorkspaceId)).toBe(true);
    await expect(backend.boards(sharedWorkspaceId)).resolves.toBeTruthy();

    render(DestructionsTab, {
      props: { store, locale: 'en', timeZone: 'UTC' },
    });

    await fireEvent.input(screen.getByTestId('operator-purge-org-id'), {
      target: { value: sharedOrgId },
    });
    await fireEvent.input(screen.getByTestId('operator-purge-org-confirm-id'), {
      target: { value: sharedOrgId },
    });
    await fireEvent.input(screen.getByTestId('operator-purge-org-reason'), {
      target: { value: 'Org shutdown complete' },
    });
    await fireEvent.click(screen.getByTestId('operator-purge-org-submit'));

    await screen.findByTestId('operator-purge-org-status');
    // After purge, the shared workspace is unreachable and no longer listed.
    expect((await backend.workspaces()).some((w) => w.id === sharedWorkspaceId)).toBe(false);
    await expect(backend.boards(sharedWorkspaceId)).rejects.toMatchObject({ status: 404 });
    await expect(backend.categories(sharedWorkspaceId)).rejects.toMatchObject({ status: 404 });
    expect(world.workspaceMembers.size).toBe(0);
  });
});

describe('setUserAdmin in SubjectActionPanel', () => {
  it('grants and revokes instance admin after confirmation, and refuses revoking the last admin', async () => {
    const { world, readerId, otherId, api, store } = await setupOperator();
    const adminSpy = vi.spyOn(api, 'setUserAdmin');
    const other = world.users.get(otherId);
    if (!other) throw new Error('expected other user');
    other.isAdmin = false;

    const results = await store.searchUsers(other.username, 'Privilege check');
    const target = results?.find((u) => u.id === otherId);
    if (!target) throw new Error('expected search result');

    const { rerender } = render(SubjectActionPanel, {
      props: { store, user: target, locale: 'en', timeZone: 'UTC' },
    });

    // Grant instance admin.
    expect(screen.getByTestId('operator-action-admin')).toHaveTextContent('Grant instance admin');
    await fireEvent.click(screen.getByTestId('operator-action-admin'));
    const grantDialog = await screen.findByTestId('confirm-dialog');
    await fireEvent.click(
      within(grantDialog).getByRole('button', { name: 'Grant instance admin' }),
    );

    await waitFor(() => {
      expect(screen.getByTestId('operator-action-status')).toHaveTextContent(
        `Granted instance administrator privileges to ${other.username}.`,
      );
    });
    expect(adminSpy).toHaveBeenCalledWith(otherId, true);

    const granted = store.searchResults.find((u) => u.id === otherId);
    if (!granted) throw new Error('expected updated search result');
    expect(granted.isAdmin).toBe(true);
    await rerender({ store, user: granted, locale: 'en', timeZone: 'UTC' });

    // Revoke instance admin.
    expect(screen.getByTestId('operator-action-admin')).toHaveTextContent('Revoke instance admin');
    await fireEvent.click(screen.getByTestId('operator-action-admin'));
    const revokeDialog = await screen.findByTestId('confirm-dialog');
    await fireEvent.click(
      within(revokeDialog).getByRole('button', { name: 'Revoke instance admin' }),
    );

    await waitFor(() => {
      expect(screen.getByTestId('operator-action-status')).toHaveTextContent(
        `Revoked instance administrator privileges from ${other.username}.`,
      );
    });
    expect(adminSpy).toHaveBeenCalledWith(otherId, false);

    // Revoking the sole remaining instance admin shows the last_admin refusal.
    const self = world.users.get(readerId);
    if (!self) throw new Error('expected self user');
    const selfResults = await store.searchUsers(self.username, 'Self privilege check');
    const selfSummary = selfResults?.find((u) => u.id === readerId);
    if (!selfSummary) throw new Error('expected self summary');
    await rerender({ store, user: selfSummary, locale: 'en', timeZone: 'UTC' });

    await fireEvent.click(screen.getByTestId('operator-action-admin'));
    const selfDialog = await screen.findByTestId('confirm-dialog');
    await fireEvent.click(
      within(selfDialog).getByRole('button', { name: 'Revoke instance admin' }),
    );

    await waitFor(() => {
      expect(screen.getByTestId('operator-action-problem')).toHaveTextContent(
        'This account is the last instance administrator, so administrator privileges cannot be revoked.',
      );
    });
    expect(world.users.get(readerId)?.isAdmin).toBe(true);
  });
});

async function openDestructionsTab(
  setupWorld?: (world: ReturnType<typeof seedWorld>['world'], readerId: string) => void,
  wrapApi?: (api: OperatorAdminApi) => OperatorAdminApi,
) {
  const { world, readerId } = seedWorld(await loadTemplates());
  world.passwords.set(readerId, 'operator-pass-1234');
  world.passwordConfirmedAt.set(readerId, world.now());
  ensureSeedComplianceLogs(world, readerId);
  setupWorld?.(world, readerId);
  const baseApi: OperatorAdminApi = new MemoryOperatorAdmin(world, readerId);
  const store = new OperatorAdminStore(wrapApi ? wrapApi(baseApi) : baseApi);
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
  await fireEvent.click(screen.getByTestId('operator-tab-destructions'));
  await waitFor(() => {
    expect(screen.getByTestId('operator-pending-deletions-section')).toBeInTheDocument();
  });
  return { world, readerId, store };
}

describe('operatorListPendingOrgDeletions in DestructionsTab', () => {
  it('requests GET /api/v1/operator/organizations/pending-deletions with limit and cursor', async () => {
    const requested: string[] = [];
    vi.stubGlobal('fetch', (url: string) => {
      requested.push(url);
      return Promise.resolve(
        new Response(
          JSON.stringify({
            entries: [
              {
                orgId: 'org-1',
                name: 'Alpha Lab',
                requestedAt: 1_700_000_000_000,
                purgeDueAt: 1_702_592_000_000,
                requestedBy: 'u-1',
              },
            ],
            nextCursor: '1702592000000:org-1',
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        ),
      );
    });
    const api = new ServerOperatorAdmin(new Http(''));
    const page = await api.listPendingOrgDeletions({ limit: 20, cursor: 'abc' });
    expect(requested).toEqual([
      '/api/v1/operator/organizations/pending-deletions?limit=20&cursor=abc',
    ]);
    expect(page.entries[0]?.name).toBe('Alpha Lab');
    expect(page.nextCursor).toBe('1702592000000:org-1');
  });

  it('orders pending deletions by purgeDueAt ascending then orgId ascending and rejects bad cursors', async () => {
    const { world, readerId } = seedWorld([]);
    world.passwordConfirmedAt.set(readerId, world.now());
    const api = new MemoryOperatorAdmin(world, readerId);
    world.pendingOrgDeletions.add('org-b');
    world.pendingOrgDeletions.add('org-a');
    world.pendingOrgDeletions.add('org-early');
    world.pendingOrgDeletionDetails.set('org-b', {
      name: 'Beta',
      requestedAt: 100,
      purgeDueAt: 2000,
    });
    world.pendingOrgDeletionDetails.set('org-a', {
      name: 'Alpha',
      requestedAt: 100,
      purgeDueAt: 2000,
    });
    world.pendingOrgDeletionDetails.set('org-early', {
      name: 'Early',
      requestedAt: 50,
      purgeDueAt: 1000,
    });

    const page1 = await api.listPendingOrgDeletions({ limit: 2 });
    expect(page1.entries.map((e) => e.orgId)).toEqual(['org-early', 'org-a']);
    const page2 = await api.listPendingOrgDeletions({
      limit: 2,
      cursor: page1.nextCursor ?? undefined,
    });
    expect(page2.entries.map((e) => e.orgId)).toEqual(['org-b']);
    expect(page2.nextCursor).toBeNull();

    let caught: unknown;
    try {
      await api.listPendingOrgDeletions({ cursor: 'malformed' });
    } catch (error) {
      caught = error;
    }
    expect(isBackendError(caught) && caught.status === 400).toBe(true);
  });

  it('shows empty state, error/retry recovery, Load more, and one-click Purge confirmation dialog', async () => {
    await openDestructionsTab();
    await waitFor(() => {
      expect(screen.getByTestId('operator-pending-deletions-rows')).toHaveTextContent(
        /No organizations are currently waiting to be deleted/i,
      );
    });
    expect(screen.getByTestId('operator-purge-org-panel')).toBeInTheDocument();
    cleanup();

    // Error + retry + cursor Load more + one-click Purge dialog.
    let attempts = 0;
    const requestedAt = Date.UTC(2026, 10, 1, 9, 0, 0);
    const due1 = Date.UTC(2026, 11, 1, 9, 0, 0);
    const due2 = Date.UTC(2026, 11, 5, 9, 0, 0);
    await openDestructionsTab(
      (world) => {
        world.pendingOrgDeletions.add('org-pending-1');
        world.pendingOrgDeletionDetails.set('org-pending-1', {
          name: 'Soonest Org',
          requestedAt,
          purgeDueAt: due1,
        });
        world.pendingOrgDeletions.add('org-pending-2');
        world.pendingOrgDeletionDetails.set('org-pending-2', {
          name: 'Later Org',
          requestedAt,
          purgeDueAt: due2,
        });
      },
      (api) => {
        const orig = api.listPendingOrgDeletions?.bind(api);
        if (!orig) throw new Error('expected listPendingOrgDeletions');
        api.listPendingOrgDeletions = (query) => {
          attempts += 1;
          if (attempts === 1) {
            return Promise.reject(new BackendError(503, { detail: 'temporary outage' }));
          }
          return orig({ ...query, limit: 1 });
        };
        return api;
      },
    );

    await waitFor(() => {
      expect(screen.getByTestId('operator-pending-deletions-error')).toBeInTheDocument();
    });
    await fireEvent.click(screen.getByTestId('operator-pending-deletions-retry'));

    const rows = screen.getByTestId('operator-pending-deletions-rows');
    await waitFor(() => {
      expect(rows).toHaveTextContent('Soonest Org');
      expect(rows).toHaveTextContent('org-pending-1');
    });
    expect(rows).not.toHaveTextContent('Later Org');

    await fireEvent.click(screen.getByTestId('operator-pending-deletions-more'));
    await waitFor(() => {
      expect(rows).toHaveTextContent('Later Org');
    });
    expect(screen.queryByTestId('operator-pending-deletions-more')).toBeNull();

    const purgeButton = rows.querySelector<HTMLButtonElement>(
      '[data-testid="operator-pending-deletion-purge"][data-org-id="org-pending-1"]',
    );
    if (!purgeButton) throw new Error('expected purge button for org-pending-1');
    await fireEvent.click(purgeButton);
    const dialog = await screen.findByTestId('operator-pending-deletion-confirm-dialog');
    expect(dialog).toHaveTextContent('Soonest Org');
    expect(within(dialog).getByTestId('operator-pending-deletion-confirm-submit')).toBeDisabled();

    await fireEvent.input(within(dialog).getByTestId('operator-pending-deletion-confirm-reason'), {
      target: { value: 'Verified administrator immediate purge request #77' },
    });
    await fireEvent.click(within(dialog).getByTestId('operator-pending-deletion-confirm-submit'));

    await waitFor(() => {
      expect(screen.queryByTestId('operator-pending-deletion-confirm-dialog')).toBeNull();
    });
    expect(screen.getByTestId('operator-pending-deletions-status')).toHaveTextContent(
      'org-pending-1',
    );
    await waitFor(() => {
      expect(rows).not.toHaveTextContent('org-pending-1');
      expect(rows).toHaveTextContent('Later Org');
    });
    expect(screen.getByTestId('operator-destruction-rows')).toHaveTextContent(
      'Verified administrator immediate purge request #77',
    );
  });

  it('aborts purge, refreshes list, and alerts when pending schedule changed before confirm', async () => {
    const requestedAt = Date.UTC(2026, 10, 1, 9, 0, 0);
    const due1 = Date.UTC(2026, 11, 1, 9, 0, 0);
    const purgeSpy = vi.fn<(orgId: string, reason: string) => void>();
    const { world } = await openDestructionsTab(
      (w) => {
        w.pendingOrgDeletions.add('org-resched-1');
        w.pendingOrgDeletionDetails.set('org-resched-1', {
          name: 'Rescheduled Org',
          requestedAt,
          purgeDueAt: due1,
        });
      },
      (api) => {
        const orig = api.purgeOrganization?.bind(api);
        if (!orig) throw new Error('expected purgeOrganization');
        api.purgeOrganization = (orgId, reason) => {
          purgeSpy(orgId, reason);
          return orig(orgId, reason);
        };
        return api;
      },
    );

    const rows = screen.getByTestId('operator-pending-deletions-rows');
    await waitFor(() => {
      expect(rows).toHaveTextContent('Rescheduled Org');
    });
    const purgeBtn = rows.querySelector<HTMLButtonElement>(
      '[data-testid="operator-pending-deletion-purge"][data-org-id="org-resched-1"]',
    );
    if (!purgeBtn) throw new Error('expected purge button');
    await fireEvent.click(purgeBtn);
    const dialog = await screen.findByTestId('operator-pending-deletion-confirm-dialog');

    // Before operator confirms, org deletion schedule is extended on the server.
    world.pendingOrgDeletionDetails.set('org-resched-1', {
      name: 'Rescheduled Org',
      requestedAt,
      purgeDueAt: due1 + 86_400_000,
    });

    await fireEvent.input(within(dialog).getByTestId('operator-pending-deletion-confirm-reason'), {
      target: { value: 'Stale confirm check' },
    });
    await fireEvent.click(within(dialog).getByTestId('operator-pending-deletion-confirm-submit'));

    await waitFor(() => {
      expect(screen.queryByTestId('operator-pending-deletion-confirm-dialog')).toBeNull();
    });
    expect(purgeSpy).not.toHaveBeenCalled();
    expect(screen.getByTestId('operator-pending-deletions-action-error')).toHaveTextContent(
      /scheduled deletion changed/i,
    );
  });

  it('blocks dismissing confirm dialog while purge is in flight and deduplicates cursor pages', async () => {
    const requestedAt = Date.UTC(2026, 10, 1, 9, 0, 0);
    const due1 = Date.UTC(2026, 11, 1, 9, 0, 0);
    const due2 = Date.UTC(2026, 11, 5, 9, 0, 0);
    let releasePurge: (() => void) | undefined;
    const { store, world, readerId } = await openDestructionsTab(
      (w) => {
        w.pendingOrgDeletions.add('org-busy-1');
        w.pendingOrgDeletionDetails.set('org-busy-1', {
          name: 'Busy Org',
          requestedAt,
          purgeDueAt: due1,
        });
      },
      (api) => {
        let calls = 0;
        const origList = api.listPendingOrgDeletions?.bind(api);
        const origPurge = api.purgeOrganization?.bind(api);
        if (!origList || !origPurge) throw new Error('expected pending deletions & purge API');
        api.listPendingOrgDeletions = (query) => {
          calls += 1;
          // Page 1 returns org-busy-1 with nextCursor; page 2 returns duplicate org-busy-1 + org-busy-2.
          if (calls === 1) {
            return Promise.resolve({
              entries: [
                {
                  orgId: 'org-busy-1',
                  name: 'Busy Org',
                  requestedAt,
                  purgeDueAt: due1,
                  requestedBy: null,
                },
              ],
              nextCursor: 'cursor-2',
            });
          }
          if (calls === 2) {
            return Promise.resolve({
              entries: [
                {
                  orgId: 'org-busy-1',
                  name: 'Busy Org',
                  requestedAt,
                  purgeDueAt: due1,
                  requestedBy: null,
                },
                {
                  orgId: 'org-busy-2',
                  name: 'Second Org',
                  requestedAt,
                  purgeDueAt: due2,
                  requestedBy: null,
                },
              ],
              nextCursor: null,
            });
          }
          return origList(query);
        };
        api.purgeOrganization = async (orgId, reason) => {
          await new Promise<void>((resolve) => {
            releasePurge = resolve;
          });
          await origPurge(orgId, reason);
        };
        return api;
      },
    );

    const rows = screen.getByTestId('operator-pending-deletions-rows');
    await waitFor(() => {
      expect(rows).toHaveTextContent('Busy Org');
    });
    await fireEvent.click(screen.getByTestId('operator-pending-deletions-more'));
    await waitFor(() => {
      expect(rows).toHaveTextContent('Second Org');
    });
    // Duplicate org-busy-1 across pages is deduplicated cleanly.
    expect(store.pendingDeletions.entries.map((entry) => entry.orgId)).toEqual([
      'org-busy-1',
      'org-busy-2',
    ]);

    const purgeBtn = rows.querySelector<HTMLButtonElement>(
      '[data-testid="operator-pending-deletion-purge"][data-org-id="org-busy-1"]',
    );
    if (!purgeBtn) throw new Error('expected purge button');
    await fireEvent.click(purgeBtn);
    const dialog = await screen.findByTestId('operator-pending-deletion-confirm-dialog');
    await fireEvent.input(within(dialog).getByTestId('operator-pending-deletion-confirm-reason'), {
      target: { value: 'In-flight guard check' },
    });
    await fireEvent.click(within(dialog).getByTestId('operator-pending-deletion-confirm-submit'));

    await waitFor(() => {
      expect(within(dialog).getByTestId('operator-pending-deletion-confirm-cancel')).toBeDisabled();
    });
    await fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(screen.getByTestId('operator-pending-deletion-confirm-dialog')).toBeInTheDocument();

    releasePurge?.();
    await waitFor(() => {
      expect(screen.queryByTestId('operator-pending-deletion-confirm-dialog')).toBeNull();
    });

    // MemoryOperatorAdmin async methods reject promises instead of throwing synchronously.
    world.passwordConfirmedAt.delete(readerId);
    const freshApi = new MemoryOperatorAdmin(world, readerId);
    await expect(freshApi.listPendingOrgDeletions()).rejects.toMatchObject({ status: 403 });
  });
});
