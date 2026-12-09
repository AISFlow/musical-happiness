/**
 * The secret modules of the shared organizations in memory, as the server keeps them
 * (`organizations.secret_accounting_enabled`): off until the operator turns one on, and
 * told to the members of a workspace of the organization, never to its guests.
 */
import type { OperatorSecretModules } from '../plan-types.ts';

import type { World } from './world.ts';

/** What the operator reads of the secret modules of the shared organization `org`. */
export function secretModulesOf(
  world: World,
  org: { id: string; name: string },
): OperatorSecretModules {
  return {
    orgId: org.id,
    name: org.name,
    secretAccountingEnabled: world.secretAccountingOrgs.has(org.id),
  };
}

/** Turns the accounting data module of `orgId` on or off: the audit's detail of it. */
export function switchSecretModules(
  world: World,
  orgId: string,
  enabled: boolean,
): { secretAccountingEnabled: { before: boolean; after: boolean } } {
  const before = world.secretAccountingOrgs.has(orgId);
  if (enabled) world.secretAccountingOrgs.add(orgId);
  else world.secretAccountingOrgs.delete(orgId);
  return { secretAccountingEnabled: { before, after: enabled } };
}
