/**
 * The workspaces of the world in memory, as the server has them: the one its
 * people share (`World.workspace`), and every user's own space, made the
 * first time it is asked for. The own space is a workspace like another to
 * what is under it, with its owner alone in it: of anybody else's it is not
 * there (404), and nothing of it is told to anybody else.
 */
import type { UserOrganization, WorkspaceInfo } from '../workspace-types.ts';

import { BackendError } from '../problems.ts';

import { checkMemoryNewPassword } from './passwords.ts';
import { fail } from './refuse.ts';
import { copy } from './shapes.ts';
import type { World } from './world.ts';

/** Fallback shared organization ID when `world.workspace.orgId` is not explicitly seeded. */
export const MEMORY_SHARED_ORG_ID = '01930000-0000-7000-8000-00000000f001';

/** The user's own space; made, with its default category, the first time it is asked for. */
export function ownSpaceOf(world: World, userId: string): WorkspaceInfo {
  const kept = world.ownSpaces.get(userId);
  if (kept) return kept;
  const own: WorkspaceInfo = { id: world.newId(), title: '', kind: 'personal' };
  world.ownSpaces.set(userId, own);
  const now = world.now();
  world.categories.set(userId, [
    ...(world.categories.get(userId) ?? []),
    {
      id: world.newId(),
      name: 'Boards',
      userId,
      workspaceId: own.id,
      type: 'system',
      sortOrder: 0,
      containerIds: [],
      hiddenContainerIds: [],
      createdAt: now,
      updatedAt: now,
    },
  ]);
  return own;
}

/** Whether the seeded shared workspace's organization has been purged. */
function sharedOrgPurged(world: World): boolean {
  const orgId = world.workspace.orgId ?? MEMORY_SHARED_ORG_ID;
  return world.workspace.id === '' || world.purgedOrgIds.has(orgId);
}

/** The user's workspaces, as the server lists them, with what they are in each: their own space last. */
export function workspacesOf(world: World, userId: string): WorkspaceInfo[] {
  if (sharedOrgPurged(world)) return [copy(ownSpaceOf(world, userId))];
  const shared = copy(world.workspace);
  if (world.workspaceGuests.has(userId)) shared.role = 'guest';
  // The secret accounting data module is told to the members alone, as the server does.
  if (!import.meta.env.STORYBOOK) {
    const orgId = shared.orgId ?? MEMORY_SHARED_ORG_ID;
    const secret = shared.kind !== 'personal' && world.secretAccountingOrgs.has(orgId);
    if (secret && shared.role !== 'guest') shared.secretAccountingEnabled = true;
  }
  return [shared, copy(ownSpaceOf(world, userId))];
}

/** The shared organizations the user is a member of (`GET /users/me/organizations`). */
export function organizationsOf(world: World, userId: string): UserOrganization[] {
  const explicit = world.organizations.get(userId);
  if (explicit !== undefined) return explicit.map(copy);
  if (sharedOrgPurged(world)) return [];
  const { orgId, kind, title, role } = world.workspace;
  const member = world.workspaceMembers.has(userId) && !world.workspaceGuests.has(userId);
  if (orgId && kind !== 'personal' && role !== 'guest' && member) {
    return [{ id: orgId, name: title, role: 'member' }];
  }
  return [];
}

/**
 * Whether the user reads the open containers of the workspace without being on them: works
 * in it and is no guest of it (`OpenToRead`, which the server reads for no guest).
 */
export function readsOpenOnes(world: World, workspaceId: string, userId: string): boolean {
  if (workspaceId === world.workspace.id && world.workspaceGuests.has(userId)) return false;
  return workersOf(world, workspaceId).has(userId);
}

/** Who works in the workspace: its owner alone in an own space; nobody in one that is not there. */
export function workersOf(world: World, workspaceId: string): ReadonlySet<string> {
  if (workspaceId === world.workspace.id) {
    return sharedOrgPurged(world) ? new Set() : world.workspaceMembers;
  }
  for (const [owner, own] of world.ownSpaces) if (own.id === workspaceId) return new Set([owner]);
  return new Set();
}

/**
 * Gives the user a password and closes their own space to the session, as
 * the server does to a session made through a provider: it opens again to
 * the password (`confirmPassword`).
 */
export function closeOwnSpace(world: World, userId: string, password: string): void {
  const user = world.users.get(userId);
  checkMemoryNewPassword(password, {
    username: user?.username,
    email: user?.email,
    field: 'password',
  });
  world.passwords.set(userId, password);
  ownSpaceOf(world, userId).passwordRequired = true;
}

/**
 * The session gives the account's password, as the server reads it
 * (`confirmPassword`): the own space opens to it. 409 for an account that
 * has none, 400 `invalid_credentials` at the member for another password.
 */
export function confirmPassword(world: World, userId: string, password: string): void {
  const kept = world.passwords.get(userId);
  if (kept === undefined) fail(409, 'the account has no password');
  if (kept !== password) {
    const refusal = { detail: 'the password is wrong', reason: 'invalid_credentials' };
    throw new BackendError(400, {
      ...refusal,
      errors: [{ pointer: '/password', reason: refusal.reason }],
    });
  }
  world.passwordConfirmedAt.set(userId, world.now());
  ownSpaceOf(world, userId).passwordRequired = false;
}

/**
 * 404 unless the user works in the workspace: the shared one, or their own
 * space; 401 `password_sign_in_required` in an own space marked closed to the
 * session (`passwordRequired`), as the server answers a provider's session.
 */
export function checkWorkspace(world: World, userId: string, workspaceId: string): void {
  const own = ownSpaceOf(world, userId);
  const isShared = workspaceId === world.workspace.id && !sharedOrgPurged(world);
  if (!isShared && workspaceId !== own.id) {
    fail(404, 'no such workspace');
  }
  if (workspaceId === own.id && own.passwordRequired === true) {
    throw new BackendError(401, {
      reason: 'password_sign_in_required',
      detail: 'the own space opens to a session made with the password',
    });
  }
}
