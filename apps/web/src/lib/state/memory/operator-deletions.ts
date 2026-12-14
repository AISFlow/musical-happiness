/**
 * In-memory operator pending organization deletions listing and purge helpers,
 * extracted from `state/memory/operator.ts` so `operator.ts` stays well under
 * the 500-line ceiling while matching `GET /api/v1/operator/organizations/pending-deletions`
 * keyset cursor semantics (`purgeDueAt` ascending, then `orgId` ascending).
 */
import {
  BackendError,
  type PendingOrgDeletion,
  type PendingOrgDeletionPage,
  type PendingOrgDeletionsQuery,
} from '../backend.ts';

import { MEMORY_SHARED_ORG_ID } from './spaces.ts';
import {
  digestRef,
  purgeMemoryOrganization as purgeSharedOrganization,
  recordMemoryAudit,
} from './operator-shared.ts';
import { eraseUser as eraseMemoryUser } from './users.ts';
import type { World } from './world.ts';

/** Purges a pending-deletion org and clears any stored pending metadata entry. */
export async function purgeMemoryOrganization(
  world: World,
  actorUserId: string,
  orgId: string,
  reason: string,
): Promise<void> {
  await purgeSharedOrganization(world, actorUserId, orgId, reason);
  world.pendingOrgDeletionDetails.delete(orgId.trim());
}

/** Erases a user immediately as an operator, recording privilege, destruction, and audit rows. */
export async function eraseMemoryOperatorUser(
  world: World,
  actorUserId: string,
  userId: string,
  validReason: string,
  checkErasable: (id: string) => { isAdmin?: boolean },
): Promise<void> {
  checkErasable(userId);
  const subjectRef = await digestRef(userId);
  const target = checkErasable(userId);
  const wasAdmin = target.isAdmin === true;
  const now = world.now();
  eraseMemoryUser(world, userId);
  world.userEmailVerifiedAt.delete(userId);
  world.userSuspensionReason.delete(userId);
  world.userDeleteAfter.delete(userId);
  if (wasAdmin) {
    world.adminPrivilegeLog.push({
      id: world.newId(),
      actorUserId,
      actorChannel: 'erasure',
      targetUserId: userId,
      granted: false,
      reason: validReason,
      clientIp: '127.0.0.1',
      createdAt: now,
    });
  }
  world.privacyDestructionLog.push({
    id: world.newId(),
    subjectRef,
    kind: 'account_erased_operator',
    actorChannel: 'web_admin',
    actorUserId,
    reason: validReason,
    destroyedItems: { account: 1, sessions: 1, personalSpace: 1 },
    createdAt: now,
  });
  recordMemoryAudit(world, actorUserId, 'erase_user', validReason, {
    subjectUserId: userId,
    detail: { subjectRef },
  });
}

const DEFAULT_LIMIT = 50;
const MAX_LIMIT = 200;
const GRACE_MS = 30 * 24 * 60 * 60 * 1000;

function encodeCursor(purgeDueAt: number, orgId: string): string {
  return `${String(purgeDueAt)}:${orgId}`;
}

function decodeCursor(cursor: string): { purgeDueAt: number; orgId: string } {
  const sep = cursor.indexOf(':');
  if (sep <= 0 || sep >= cursor.length - 1) {
    throw new BackendError(400, {
      detail: 'invalid pending deletions cursor',
      errors: [{ pointer: '/cursor', reason: 'invalid' }],
    });
  }
  const purgeDueAt = Number(cursor.slice(0, sep));
  const orgId = cursor.slice(sep + 1);
  if (!Number.isSafeInteger(purgeDueAt) || orgId.trim() === '') {
    throw new BackendError(400, {
      detail: 'invalid pending deletions cursor',
      errors: [{ pointer: '/cursor', reason: 'invalid' }],
    });
  }
  return { purgeDueAt, orgId };
}

function orgNameOf(world: World, orgId: string): string {
  const detail = world.pendingOrgDeletionDetails.get(orgId);
  if (detail?.name) return detail.name;
  for (const orgs of world.organizations.values()) {
    const found = orgs.find((one) => one.id === orgId);
    if (found?.name) return found.name;
  }
  const sharedOrgId = world.workspace.orgId ?? MEMORY_SHARED_ORG_ID;
  if (orgId === sharedOrgId && world.workspace.title) return world.workspace.title;
  return orgId;
}

/**
 * Lists shared organizations waiting to be deleted in ascending `(purgeDueAt, orgId)` order
 * using opaque keyset cursor pagination matching `operatorListPendingOrgDeletions`.
 */
export function listMemoryPendingOrgDeletions(
  world: World,
  query: PendingOrgDeletionsQuery = {},
): PendingOrgDeletionPage {
  const rawLimit = query.limit ?? DEFAULT_LIMIT;
  if (!Number.isInteger(rawLimit) || rawLimit < 1 || rawLimit > MAX_LIMIT) {
    throw new BackendError(400, {
      detail: 'limit must be between 1 and 200',
      errors: [{ pointer: '/limit', reason: 'out_of_range' }],
    });
  }
  const cursor = query.cursor ? decodeCursor(query.cursor) : undefined;
  const now = world.now();
  const rows: PendingOrgDeletion[] = [...world.pendingOrgDeletions]
    .map((orgId) => {
      const detail = world.pendingOrgDeletionDetails.get(orgId);
      const requestedAt = detail?.requestedAt ?? now;
      const purgeDueAt = detail?.purgeDueAt ?? requestedAt + GRACE_MS;
      return {
        orgId,
        name: orgNameOf(world, orgId),
        requestedAt,
        purgeDueAt,
        ...(detail?.requestedBy === undefined ? {} : { requestedBy: detail.requestedBy }),
      };
    })
    .sort((a, b) => a.purgeDueAt - b.purgeDueAt || a.orgId.localeCompare(b.orgId));

  const filtered = cursor
    ? rows.filter(
        (row) =>
          row.purgeDueAt > cursor.purgeDueAt ||
          (row.purgeDueAt === cursor.purgeDueAt && row.orgId.localeCompare(cursor.orgId) > 0),
      )
    : rows;
  const entries = filtered.slice(0, rawLimit);
  const last = entries.at(-1);
  const nextCursor =
    filtered.length > rawLimit && last ? encodeCursor(last.purgeDueAt, last.orgId) : null;
  return { entries, nextCursor };
}
