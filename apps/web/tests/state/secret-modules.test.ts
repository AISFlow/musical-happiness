/**
 * The secret accounting data module in `/admin` and where it shows: off until the
 * operator turns it on with step-up and a reason, which is recorded; the tab's store
 * tells the shell to list the workspaces again; the members of a workspace of the
 * organization are told of it, its guests and the own space are not; and a body's `/`
 * offers the academic and filing studios only while it is on.
 */
import { describe, expect, it } from 'vitest';

import { BodyStudios } from '../../src/app/body-studios.ts';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { sharedOrgsOf } from '$lib/state/memory/privacy.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { workspacesOf } from '$lib/state/memory/spaces.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';

async function setup() {
  const { world, readerId } = seedWorld(await loadTemplates());
  world.passwords.set(readerId, 'operator-pass-1234');
  world.passwordConfirmedAt.set(readerId, world.now());
  ensureSeedComplianceLogs(world, readerId);
  const api = new MemoryOperatorAdmin(world, readerId);
  let switched = 0;
  const store = new OperatorAdminStore(api, {
    report: () => undefined,
    onSecretModulesSwitched: () => {
      switched += 1;
    },
  });
  await store.load();
  const [org] = sharedOrgsOf(world, readerId);
  if (!org) throw new Error('the seed has a shared organization');
  return { world, readerId, api, store, orgId: org.id, switches: () => switched };
}

describe('the secret modules of an organization', () => {
  it('are off until the operator turns them on with a reason, which is recorded', async () => {
    const { world, readerId, store, orgId, switches } = await setup();
    const [shared] = workspacesOf(world, readerId);
    expect(shared?.secretAccountingEnabled).toBeUndefined();

    await store.plans.load(orgId);
    expect(store.plans.secret).toMatchObject({ orgId, secretAccountingEnabled: false });
    await expect(
      store.plans.switchSecret({ secretAccountingEnabled: true, reason: '  ' }),
    ).rejects.toBeInstanceOf(BackendError);
    expect(switches()).toBe(0);

    const on = await store.plans.switchSecret({
      secretAccountingEnabled: true,
      reason: 'research pilot',
    });
    expect(on?.secretAccountingEnabled).toBe(true);
    expect(store.plans.secret).toEqual(on);
    expect(switches()).toBe(1);
    const recorded = world.operatorAuditLog.filter((each) => each.action === 'set_secret_modules');
    expect(recorded.map((each) => [each.targetOrgId, each.reason, each.detail])).toEqual([
      [orgId, 'research pilot', { secretAccountingEnabled: { before: false, after: true } }],
    ]);
    const [listed, own] = workspacesOf(world, readerId);
    expect(listed?.secretAccountingEnabled).toBe(true);
    expect(own?.secretAccountingEnabled).toBeUndefined();
  });

  it('are told to no guest of the workspace', async () => {
    const { world, readerId, api, orgId } = await setup();
    await api.setOrgSecretModules(orgId, { secretAccountingEnabled: true, reason: 'pilot' });
    const guest = [...world.workspaceMembers].find((one) => one !== readerId);
    if (!guest) throw new Error('the seed has another member');
    world.workspaceGuests.add(guest);
    const [shared] = workspacesOf(world, guest);
    expect(shared?.role).toBe('guest');
    expect(shared?.secretAccountingEnabled).toBeUndefined();
  });

  it('need step-up, as every operator operation does', async () => {
    const { world, readerId, api, orgId } = await setup();
    world.passwordConfirmedAt.delete(readerId);
    await expect(api.orgSecretModules(orgId)).rejects.toMatchObject({ status: 403 });
    await expect(
      api.setOrgSecretModules(orgId, { secretAccountingEnabled: true, reason: 'pilot' }),
    ).rejects.toMatchObject({ status: 403 });
    expect(world.secretAccountingOrgs.size).toBe(0);
  });
});

describe('the studios of a body', () => {
  it('are offered by its `/` only while the module is on', () => {
    const studios = new BodyStudios();
    expect(studios.slashFor(false)).toEqual({});
    expect(studios.slashFor(true)).toEqual({
      academic: studios.academic.show,
      filing: studios.filing.show,
    });
  });
});
