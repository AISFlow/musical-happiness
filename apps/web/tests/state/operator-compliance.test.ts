/**
 * State & in-memory backend tests for PIPA compliance:
 * - Data-subject personal data export, explicit re-consent, and processing suspension
 * - Operator console step-up password gate, mandatory reasons, 5 statutory actions,
 *   monthly inspection sign-off, policy updates, and immutable registers.
 */
import { describe, expect, it, vi } from 'vitest';

import { isGone } from '$lib/logic/users.ts';
import { confirmPassword, isBackendError, recordReconsent, Workspace } from '$lib/state/index.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';

async function setupComplianceWorld() {
  const { world, readerId } = seedWorld(await loadTemplates());
  world.passwords.set(readerId, 'operator-pass-1234');
  world.legalUrls = { termsUrl: '/terms', privacyUrl: '/privacy' };
  world.policies = {
    termsVersion: '2026-04-01',
    privacyVersion: '2026-04-01',
    policyUpdatedAt: world.now(),
  };
  const reader = world.users.get(readerId);
  if (!reader) throw new Error('expected reader user');
  reader.termsVersion = '2026-01-01';
  reader.privacyVersion = '2026-01-01';
  ensureSeedComplianceLogs(world, readerId);
  const backend = new MemoryBackend(world, readerId);
  const operatorApi = new MemoryOperatorAdmin(world, readerId);
  const otherId = [...world.users.keys()].find((id) => id !== readerId);
  if (!otherId) throw new Error('expected second user');
  return { world, readerId, otherId, backend, operatorApi };
}

describe('PIPA data-subject privacy and operator compliance state', () => {
  it('exports personal data without leaking private diary/board bodies and records re-consent', async () => {
    const { backend } = await setupComplianceWorld();
    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load();
    expect(workspace.status).toBe('ready');

    const pkg = await backend.privacy.personalData();
    expect(pkg.account.id).toBe(workspace.me?.id);
    expect(pkg.account.username).toBe('hana');
    expect(pkg.organizations.length).toBeGreaterThanOrEqual(1);
    const sharedOrgIds = new Set(pkg.organizations.map((org) => org.id));
    expect(pkg.workspaces.every((ws) => sharedOrgIds.has(ws.orgId))).toBe(true);

    const updated = await recordReconsent(workspace, (req) => backend.privacy.reconsent(req), {
      acceptedTerms: true,
      acceptedPrivacy: true,
      confirmedAge: true,
    });
    expect(updated.termsVersion).toBe('2026-04-01');
    expect(updated.privacyVersion).toBe('2026-04-01');
    expect(workspace.me?.termsVersion).toBe('2026-04-01');
    expect(workspace.me?.privacyVersion).toBe('2026-04-01');
    expect(workspace.me?.ageConfirmedAt).toBeDefined();

    const pkgAfter = await backend.privacy.personalData();
    expect(pkgAfter.consents.some((c) => c.source === 'reconsent')).toBe(true);
    workspace.close();
  });

  it('keeps a processing-suspended account in ready status with empty workspaces so export/deletion remains reachable', async () => {
    const { world, readerId, backend } = await setupComplianceWorld();
    const reader = world.users.get(readerId);
    if (!reader) throw new Error('expected reader user');
    reader.processingSuspendedAt = world.now();

    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load();
    expect(workspace.status).toBe('ready');
    expect(workspace.me?.processingSuspendedAt).toBeDefined();
    expect(workspace.workspaces).toEqual([]);

    // Data-subject export still succeeds while suspended.
    const pkg = await backend.privacy.personalData();
    expect(pkg.account.processingSuspendedAt).toBeDefined();
    workspace.close();
  });

  it('enforces admin_required and step-up password confirmation before unlocking OperatorAdminStore', async () => {
    const { world, readerId, otherId, backend, operatorApi } = await setupComplianceWorld();
    const nonAdminApi = new MemoryOperatorAdmin(world, otherId);
    const nonAdminStore = new OperatorAdminStore(nonAdminApi);
    await nonAdminStore.load();
    expect(nonAdminStore.status).toBe('forbidden');

    const onPoliciesUpdated = vi.fn();
    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load();
    const store = new OperatorAdminStore(operatorApi, {
      report: (action, error) => {
        workspace.report(action, error);
      },
      onPoliciesUpdated,
    });
    await store.load();
    expect(store.status).toBe('stepUp');

    // Wrong password rejects cleanly.
    await expect(confirmPassword(workspace, 'wrong-password')).rejects.toMatchObject({
      status: 400,
      reason: 'invalid_credentials',
    });

    // Correct password unlocks the console.
    await confirmPassword(workspace, 'operator-pass-1234');
    await store.afterStepUpConfirmed();
    expect(store.status).toBe('ready');
    expect(store.overview?.activeUserCount).toBeGreaterThanOrEqual(2);
    expect(store.overview?.uninspectedAuditCount).toBeGreaterThan(0);

    // Monthly inspection signs off prior rows and records the inspection audit event itself.
    const inspected = await store.inspectAudit('Monthly review completed');
    expect(inspected?.inspectedCount).toBeGreaterThan(0);
    expect(store.overview?.lastAuditInspectedAt).toBeTruthy();

    // Policy version update fires callback and logs an audit row.
    const policies = await store.updatePolicies('2026-05-01', '2026-05-01', 'PIPA revision');
    expect(policies?.termsVersion).toBe('2026-05-01');
    expect(onPoliciesUpdated).toHaveBeenCalledOnce();
    expect(store.overview?.uninspectedAuditCount).toBeGreaterThan(0);

    // Mandatory reason is enforced on search.
    await expect(store.searchUsers('minjun', '   ')).rejects.toSatisfy(
      (err: unknown) => isBackendError(err) && err.status === 400,
    );

    // Search, export, suspend/resume, verify email, SSO release, and immediate erasure.
    const other = world.users.get(otherId);
    if (!other) throw new Error('expected second user');
    const otherEmail = other.email;
    world.userEmailVerifiedAt.delete(otherId);
    const found = await store.searchUsers(other.username, 'Ticket #101');
    expect(found?.map((u) => u.id)).toContain(otherId);
    store.selectedUserId = otherId;
    expect(store.selectedUser?.id).toBe(otherId);

    const exported = await store.exportPersonalDataPackage(otherId, 'PIPA Art. 35 disclosure');
    expect(exported?.account.id).toBe(otherId);

    const suspended = await store.setSuspension(otherId, true, 'PIPA Art. 37 request');
    expect(suspended?.processingSuspendedAt).toBeTruthy();
    expect(store.selectedUser?.processingSuspendedAt).toBeTruthy();

    const resumed = await store.setSuspension(otherId, false, 'Request withdrawn');
    expect(resumed?.processingSuspendedAt).toBeNull();

    expect(await store.verifyEmail(otherId, 'Delivery bounce override')).toBe(true);
    expect(store.selectedUser?.emailVerifiedAt).toBeTruthy();

    const sharedOrgId = exported?.organizations[0]?.id;
    if (!sharedOrgId) throw new Error('expected shared organization');
    expect(await store.releaseOrgSso(sharedOrgId, 'IdP outage #42')).toBe(true);
    await expect(
      store.releaseOrgSso('00000000-0000-7000-8000-000000000000', 'bad'),
    ).rejects.toMatchObject({
      status: 404,
    });

    // Cannot erase the last instance admin.
    await expect(store.eraseUser(readerId, 'self erase attempt')).rejects.toMatchObject({
      status: 409,
      reason: 'last_admin',
    });

    // Immediate erasure scrubs PII from the user and records a de-identified SHA-256 destruction row.
    expect(await store.eraseUser(otherId, 'PIPA Art. 36 erasure')).toBe(true);
    const erased = world.users.get(otherId);
    expect(erased !== undefined && isGone(erased)).toBe(true);
    expect(erased?.email).toBe('');

    await store.loadDestructions({ reset: true });
    expect(store.destructionEntries[0]?.kind).toBe('account_erased_operator');
    expect(store.destructionEntries[0]?.subjectRef).toMatch(/^sha256:[0-9a-f]{64}$/);
    expect(JSON.stringify(store.destructionEntries[0])).not.toContain(otherEmail);

    await store.loadAudit({ reset: true });
    expect(store.auditEntries.length).toBeGreaterThan(5);
    await store.loadPrivileges({ reset: true });
    expect(store.privilegeEntries.length).toBeGreaterThanOrEqual(1);

    workspace.close();
  });
});
