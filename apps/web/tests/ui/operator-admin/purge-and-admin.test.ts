/**
 * Component tests for operator organization purge (`operatorPurgeOrganization`)
 * and instance administrator grant/revocation (`setUserAdmin`).
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import DestructionsTab from '$lib/features/operator-admin/DestructionsTab.svelte';
import SubjectActionPanel from '$lib/features/operator-admin/SubjectActionPanel.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { MEMORY_SHARED_ORG_ID } from '$lib/state/memory/spaces.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';

afterEach(() => {
  cleanup();
  releaseOverlayEntries();
  vi.restoreAllMocks();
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
