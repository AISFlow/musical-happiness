/** Who is in a container of the world in memory, and its public link (`container-ops.ts`). */
import type { ContainerMember } from '../../logic/wire.ts';
import type { ContainerRole, PublicLink, PublicLinkChange } from '../backend.ts';

import { fileAsNew, withoutContainer } from './categories.ts';
import { resolveMemoryJoin, withEffectiveRole } from './container-access.ts';
import { containerInWorld, type MemoryContainerContext } from './container-ops-world.ts';
import { purgeMemberExamScores } from './course-exams.ts';
import { fail } from './refuse.ts';
import { copy, memberOf, scramble } from './shapes.ts';
import * as spaces from './spaces.ts';
import type { World } from './world.ts';

function setMembers(world: World, id: string, members: ContainerMember[]): void {
  const stamped = members.map(withEffectiveRole);
  world.members.set(id, stamped);
  world.tellContainer(id, { kind: 'members', containerId: id, members: copy(stamped) });
}

function keepAnAdmin(members: readonly ContainerMember[]): void {
  if (!members.some((member) => !member.synthetic && member.role === 'admin')) {
    fail(409, 'a board keeps its last admin', { reason: 'last_admin' });
  }
}

export function joinMemoryContainer(ctx: MemoryContainerContext, id: string): ContainerMember {
  const board = containerInWorld(ctx.world, id);
  if (board.isTemplate) fail(403, 'a template cannot be joined');
  const works = spaces.workersOf(ctx.world, board.workspaceId).has(ctx.userId);
  if (board.visibility !== 'open' || !works) fail(404, 'no such open board');
  const members = ctx.world.members.get(id) ?? [];
  const role = board.minimumRole === 'admin' ? 'editor' : board.minimumRole || 'editor';
  const joined = resolveMemoryJoin(members, id, ctx.userId, role);
  if (joined.next) setMembers(ctx.world, id, joined.next);
  if (joined.added) fileAsNew(ctx.world, ctx.userId, board);
  return copy(joined.member);
}

export function addMemoryMember(
  ctx: MemoryContainerContext,
  id: string,
  userId: string,
  role: ContainerRole,
): ContainerMember {
  const into = containerInWorld(ctx.world, id, 'shared').workspaceId;
  if (!spaces.workersOf(ctx.world, into).has(userId)) {
    fail(400, 'no such user', { field: 'userId' });
  }
  const members = ctx.world.members.get(id) ?? [];
  const existing = members.find((member) => member.userId === userId);
  if (existing) return withEffectiveRole(copy(existing));
  const member = withEffectiveRole(memberOf(id, userId, role));
  setMembers(ctx.world, id, [...members, member]);
  fileAsNew(ctx.world, userId, containerInWorld(ctx.world, id));
  ctx.world.tellUsers([userId], {
    kind: 'container',
    container: copy(containerInWorld(ctx.world, id)),
  });
  return copy(member);
}

export function setMemoryMemberRole(
  ctx: MemoryContainerContext,
  id: string,
  userId: string,
  role: ContainerRole,
): ContainerMember {
  containerInWorld(ctx.world, id, 'shared');
  const members = ctx.world.members.get(id) ?? [];
  const existing = members.find((member) => member.userId === userId);
  if (!existing) fail(404, 'no such member');
  const member = withEffectiveRole({
    ...memberOf(id, userId, role),
    ...(existing.inheritedRole ? { inheritedRole: existing.inheritedRole } : {}),
  });
  const next = members.map((one) => (one.userId === userId ? member : one));
  keepAnAdmin(next);
  setMembers(ctx.world, id, next);
  return copy(member);
}

/** The members of a shared container, in no order. */
export function memoryMembers(ctx: MemoryContainerContext, id: string): ContainerMember[] {
  containerInWorld(ctx.world, id, 'shared');
  return scramble(ctx.world.members.get(id) ?? []).map((member) => withEffectiveRole(copy(member)));
}

/** The public link of a shared container: off, without a token, until it is set. */
export function memoryPublicLink(ctx: MemoryContainerContext, id: string): PublicLink {
  containerInWorld(ctx.world, id, 'shared');
  return copy(ctx.world.publicLinks.get(id) ?? { enabled: false, token: '' });
}

export function removeMemoryMember(ctx: MemoryContainerContext, id: string, userId: string): void {
  const container = containerInWorld(ctx.world, id, 'shared');
  const members = ctx.world.members.get(id) ?? [];
  const existing = members.find((member) => member.userId === userId);
  if (!existing) return;
  const next = existing.inheritedRole
    ? members.map((member) =>
        member.userId === userId
          ? {
              ...member,
              role: existing.inheritedRole ?? member.role,
              effectiveRole: existing.inheritedRole ?? member.role,
              synthetic: true,
            }
          : member,
      )
    : members.filter((member) => member.userId !== userId);
  keepAnAdmin(next);
  if (!existing.inheritedRole) {
    purgeMemberExamScores(ctx.world, id, userId);
    withoutContainer(ctx.world, userId, container);
  }
  setMembers(ctx.world, id, next);
  if (!existing.inheritedRole) ctx.world.tellGone(userId, id);
}

export function setMemoryPublicLink(
  ctx: MemoryContainerContext,
  id: string,
  change: PublicLinkChange,
): PublicLink {
  containerInWorld(ctx.world, id, 'shared');
  const before = ctx.world.publicLinks.get(id);
  const token =
    !before?.token || change.regenerate ? ctx.world.newId().replaceAll('-', '') : before.token;
  const link = { enabled: change.enabled, token };
  ctx.world.publicLinks.set(id, link);
  return copy(link);
}
