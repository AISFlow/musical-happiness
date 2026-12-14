/**
 * Content belongs to members: open boards ask others to join; private ones are
 * missing. An open wiki is read by whoever works in the workspace, as a viewer
 * reads it, without joining it: only joined do they write in it. A guest of the
 * workspace (`World.workspaceGuests`) reads only what it was added to.
 *
 * Test/Storybook memory-only RBAC helpers (`permissionsOfRole`, `effectiveRoleOf`,
 * `assignableWorkspaceRoles`, comment rights) live strictly here so production
 * code never computes shadow RBAC tables.
 */
import type {
  ContainerPermissions,
  MemberRole,
  MyContainerPermissions,
} from '../../logic/container-members.ts';
import type { Container, ContainerKind, ContainerMember } from '../../logic/wire.ts';
import {
  INITIAL_MEMBERS_MAX,
  type InitialContainerMember,
  type InitialContainerMembers,
  type InitialContainerTeam,
} from '../backend.ts';
import type { WorkspaceRole } from '../people-types.ts';

import { fileAsNew } from './categories.ts';
import { roleOn, type Role } from './comments.ts';
import { fail } from './refuse.ts';
import { memberOf } from './shapes.ts';
import { readsOpenOnes, workspacesOf } from './spaces.ts';
import type { World } from './world.ts';

const MEMORY_ROLE_RANK: Record<Exclude<MemberRole, ''>, number> = {
  viewer: 1,
  commenter: 2,
  editor: 3,
  admin: 4,
};

/** Memory double of `ContainerMember::effective_role`: higher of direct and inherited role. */
export function effectiveRoleOf(
  role: Exclude<MemberRole, ''>,
  inheritedRole?: Exclude<MemberRole, 'admin' | ''>,
): Exclude<MemberRole, ''> {
  if (!inheritedRole) return role;
  return MEMORY_ROLE_RANK[inheritedRole] > MEMORY_ROLE_RANK[role] ? inheritedRole : role;
}

/** Stamps a container member DTO with its server-derived `effectiveRole`. */
export function withEffectiveRole(member: ContainerMember): ContainerMember {
  return { ...member, effectiveRole: effectiveRoleOf(member.role, member.inheritedRole) };
}

/** Memory double of the server's container permission table (test/Storybook only). */
export function permissionsOfRole(
  role: MemberRole,
  options: {
    isGuest?: boolean;
    isWorkspaceAdmin?: boolean;
    isTemplate?: boolean;
    kind?: ContainerKind;
  } = {},
): ContainerPermissions {
  const effective: MemberRole = options.isGuest && role === 'admin' ? 'editor' : role;
  const isAdmin = effective === 'admin';
  const isEditor = isAdmin || effective === 'editor';
  const isCommenter = isEditor || effective === 'commenter';
  const wsAdmin = Boolean(options.isWorkspaceAdmin) && !options.isGuest;
  const isTemplate = Boolean(options.isTemplate);
  const isDiary = options.kind === 'diary';
  return {
    canEdit: isEditor,
    canComment: isCommenter && !isTemplate,
    canManageProperties: isEditor,
    canManageVisibility: isAdmin,
    canManageRoles: (isAdmin || wsAdmin) && !isDiary,
    canDelete: isAdmin || wsAdmin,
    canShare: isAdmin && !isTemplate && !isDiary,
    canManageOthersComments: isAdmin && !isTemplate,
  };
}

/** Memory double of `permissions::assignable_workspace_roles`. */
export function assignableWorkspaceRoles(
  actorRole: WorkspaceRole | undefined,
  isPersonal: boolean,
  current: WorkspaceRole,
  adminCount: number,
): WorkspaceRole[] {
  if (isPersonal || actorRole !== 'admin') return [];
  if (current === 'guest') return ['guest'];
  if (current === 'admin') return adminCount <= 1 ? ['admin'] : ['admin', 'member'];
  return ['admin', 'member', 'guest'];
}

/** Highest container role inherited by `userId` through `world.containerTeams` / `world.teamMembers`. */
export function inheritedTeamRoleOn(
  world: World,
  userId: string,
  containerId: string,
): Exclude<MemberRole, 'admin' | ''> | undefined {
  const grants = world.containerTeams.get(containerId);
  if (!grants || grants.length === 0) return undefined;
  let best: Exclude<MemberRole, 'admin' | ''> | undefined;
  for (const grant of grants) {
    if (!world.teamMembers.get(grant.teamId)?.has(userId)) continue;
    if (!best || MEMORY_ROLE_RANK[grant.role] > MEMORY_ROLE_RANK[best]) best = grant.role;
  }
  return best;
}

function effectiveContainerRole(world: World, userId: string, containerId: string): MemberRole {
  const direct = roleOn(world.members.get(containerId) ?? [], userId);
  const inherited = inheritedTeamRoleOn(world, userId, containerId);
  if (direct === '') return inherited ?? '';
  return effectiveRoleOf(direct, inherited);
}

/**
 * The reader's role on a board or a wiki of the `kind` (the server answers a wiki to an
 * operation of cards as a board that is not there); `any` for one of either.
 */
export function memberRole(
  world: World,
  userId: string,
  containerId: string,
  kind: ContainerKind | 'any' = 'board',
): Exclude<Role, ''> {
  const container = world.containers.get(containerId);
  if (!container || (kind !== 'any' && container.kind !== kind)) fail(404, 'no such board');
  const role = effectiveContainerRole(world, userId, containerId);
  if (role !== '') return role;
  const works = readsOpenOnes(world, container.workspaceId, userId);
  if (
    (isOpenToRead(container) || (container.isTemplate && container.visibility === 'open')) &&
    works
  ) {
    return 'viewer';
  }
  if (container.isBuiltin) return 'viewer';
  fail(404, 'no such board');
}

/**
 * Whether the user reads the board, wiki, course, or trip: has a role on it, or works in
 * the workspace of an open non-diary container and is no guest of it.
 */
export function reads(world: World, userId: string, containerId: string): boolean {
  const container = world.containers.get(containerId);
  if (!container) return false;
  if (effectiveContainerRole(world, userId, containerId) !== '') return true;
  if (container.isBuiltin) return true;
  return (
    (isOpenToRead(container) || (container.isTemplate && container.visibility === 'open')) &&
    readsOpenOnes(world, container.workspaceId, userId)
  );
}

/** Caller-specific `MyContainerPermissions` in the memory world (`myPermissions` / `container`). */
export function memoryPermissionsOf(
  world: World,
  userId: string,
  containerId: string,
): MyContainerPermissions {
  const container = world.containers.get(containerId) ?? fail(404, 'no such board');
  const role = effectiveContainerRole(world, userId, containerId);
  const wsInfo = workspacesOf(world, userId).find((w) => w.id === container.workspaceId);
  const isWorkspaceAdmin = wsInfo?.role === 'admin';
  const isGuest = wsInfo?.role === 'guest';
  if (role === '' && !isWorkspaceAdmin && !reads(world, userId, containerId)) {
    fail(404, 'no such board');
  }
  const base = permissionsOfRole(role, {
    isGuest,
    isWorkspaceAdmin,
    isTemplate: container.isTemplate,
    kind: container.kind,
  });
  if (isOpenToRead(container) && readsOpenOnes(world, container.workspaceId, userId)) {
    const joinRole: Exclude<MemberRole, ''> =
      container.minimumRole === 'admin' ? 'editor' : container.minimumRole || 'editor';
    if (role === '' || MEMORY_ROLE_RANK[role] < MEMORY_ROLE_RANK[joinRole]) {
      const joinPermissions = permissionsOfRole(joinRole, {
        isGuest: false,
        isWorkspaceAdmin,
        isTemplate: false,
        kind: container.kind,
      });
      return { ...base, joinPermissions, joinRole };
    }
  }
  return base;
}

/** Resolves adding or upgrading `userId` when joining an open container in memory. */
export function resolveMemoryJoin(
  members: readonly ContainerMember[],
  containerId: string,
  userId: string,
  role: Exclude<MemberRole, ''>,
): { member: ContainerMember; next?: ContainerMember[]; added: boolean } {
  const existing = members.find((member) => member.userId === userId);
  if (!existing) {
    const member = withEffectiveRole(memberOf(containerId, userId, role));
    return { member, next: [...members, member], added: true };
  }
  const current = effectiveRoleOf(existing.role, existing.inheritedRole);
  if (!existing.synthetic && MEMORY_ROLE_RANK[current] >= MEMORY_ROLE_RANK[role]) {
    return { member: withEffectiveRole(existing), added: false };
  }
  const raised = withEffectiveRole({ ...existing, role, synthetic: false });
  return {
    member: raised,
    next: members.map((one) => (one.userId === userId ? raised : one)),
    added: false,
  };
}

/** Memory double of per-comment `canEdit` / `canDelete` on block comment list reads. */
export function memoryCommentRights(
  world: World,
  userId: string,
  containerId: string,
  createdBy: string,
): { canEdit: boolean; canDelete: boolean } {
  const perms = memoryPermissionsOf(world, userId, containerId);
  const allowed = perms.canManageOthersComments || (perms.canComment && createdBy === userId);
  return { canEdit: allowed, canDelete: allowed };
}

/** Memory double of per-message `canEdit` / `canDelete` on inline comment reads. */
export function memoryInlineCommentRights(
  world: World,
  userId: string,
  containerId: string,
  authorId: string | null | undefined,
): { canEdit: boolean; canDelete: boolean } {
  if (!world.containers.has(containerId)) {
    const own = authorId === userId;
    return { canEdit: own, canDelete: own };
  }
  const perms = memoryPermissionsOf(world, userId, containerId);
  const own = authorId === userId;
  return {
    canEdit: perms.canComment && own,
    canDelete: perms.canComment && (own || perms.canManageOthersComments),
  };
}

/** An open board, wiki, journal, course, or trip: read by whoever works in its workspace (`OpenToRead`). */
export function isOpenToRead(container: {
  visibility: string;
  kind?: string;
  isTemplate?: boolean;
}): boolean {
  if (container.visibility !== 'open' || container.isTemplate) return false;
  const kind = container.kind ?? 'board';
  return (
    kind === 'board' ||
    kind === 'wiki' ||
    kind === 'journal' ||
    kind === 'course' ||
    kind === 'trip'
  );
}

/** Alias kept for existing callers: open wikis and courses are read without joining. */
export const isOpenWiki = isOpenToRead;

/** Validates initial direct user and team grants before creating a container in memory. */
export function checkInitialMemoryMembers(
  world: World,
  workspaceId: string,
  creatorId: string,
  members?: InitialContainerMembers,
): { users: InitialContainerMember[]; teams: InitialContainerTeam[] } {
  const usersIn = members?.users ?? [];
  const teamsIn = members?.teams ?? [];
  if (usersIn.length > INITIAL_MEMBERS_MAX) {
    fail(400, 'too many initial users', { field: 'members/users' });
  }
  if (teamsIn.length > INITIAL_MEMBERS_MAX) {
    fail(400, 'too many initial teams', { field: 'members/teams' });
  }
  const isShared = workspaceId === world.workspace.id;
  const seenUsers = new Set<string>();
  const users: InitialContainerMember[] = [];
  for (const entry of usersIn) {
    if (!entry.userId || seenUsers.has(entry.userId)) {
      fail(400, 'duplicate or invalid initial user', { field: 'members/users' });
    }
    seenUsers.add(entry.userId);
    if (entry.userId === creatorId) {
      if (entry.role !== 'admin') fail(400, 'creator must be admin', { field: 'members/users' });
      continue;
    }
    if (!isShared || !world.workspaceMembers.has(entry.userId)) {
      fail(400, 'no such workspace member', { field: 'members/users' });
    }
    if (world.workspaceGuests.has(entry.userId) && entry.role === 'admin') {
      fail(403, 'a guest cannot be an admin', { reason: 'guest_role_limit' });
    }
    users.push({ userId: entry.userId, role: entry.role });
  }
  const seenTeams = new Set<string>();
  const teams: InitialContainerTeam[] = [];
  const allowedTeamRoles = new Set<string>(['editor', 'commenter', 'viewer']);
  for (const entry of teamsIn) {
    if (!isShared || !entry.teamId || seenTeams.has(entry.teamId)) {
      fail(400, 'invalid or duplicate initial team', { field: 'members/teams' });
    }
    if (!allowedTeamRoles.has(entry.role)) {
      fail(400, 'teams cannot hold admin role', { field: 'members/teams' });
    }
    seenTeams.add(entry.teamId);
    teams.push({ teamId: entry.teamId, role: entry.role });
  }
  return { users, teams };
}

/** Writes validated initial direct users & teams alongside the creator on a newly created container. */
export function applyInitialMemoryMembers(
  world: World,
  container: Container,
  creatorId: string,
  checked: { users: InitialContainerMember[]; teams: InitialContainerTeam[] },
): void {
  const members = [
    memberOf(container.id, creatorId, 'admin'),
    ...checked.users.map((entry) => memberOf(container.id, entry.userId, entry.role)),
  ];
  world.members.set(container.id, members);
  for (const entry of checked.users) fileAsNew(world, entry.userId, container);
  if (checked.teams.length > 0) {
    world.containerTeams.set(container.id, checked.teams);
    for (const grant of checked.teams) {
      for (const uid of world.teamMembers.get(grant.teamId) ?? []) fileAsNew(world, uid, container);
    }
  }
}

/** A local blob URL grants direct access, so do not make or return it for a nonmember. */
export function memberFileUrl(
  world: World,
  userId: string,
  containerId: string,
  fileId: string,
): string | undefined {
  if (!reads(world, userId, containerId)) return undefined;
  const file = world.files.get(fileId);
  if (file?.containerId !== containerId || !file.blob) return undefined;
  file.url ??= URL.createObjectURL(file.blob);
  return file.url;
}
