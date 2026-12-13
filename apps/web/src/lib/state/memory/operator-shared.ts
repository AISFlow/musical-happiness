/**
 * What the in-memory operator endpoints share: the checks of their text fields, the
 * digests that stand for people and addresses, the paging of their registers, and the
 * overview's counts.
 */
import { isGone } from '../../logic/users.ts';
import {
  BackendError,
  refusedMember,
  type OperatorAuditEntry,
  type OperatorOverview,
  type OperatorRegisterQuery,
  type OperatorUserSummary,
  type User,
} from '../backend.ts';

import { sharedOrgsOf } from './privacy.ts';
import { copy } from './shapes.ts';
import { MEMORY_SHARED_ORG_ID } from './spaces.ts';
import type { World } from './world.ts';

const DEFAULT_LIMIT = 50;
const MAX_LIMIT = 200;
export const REASON_MAX_CHARS = 500;

function hasControlChar(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
}

export function checkTextField(
  field: string,
  raw: string,
  maxChars: number,
  required: boolean,
): string {
  const trimmed = raw.trim();
  if (required && trimmed === '') {
    throw new BackendError(400, {
      detail: `${field} is required`,
      errors: [refusedMember(field, `${field} is required`, 'required')],
    });
  }
  if (Array.from(trimmed).length > maxChars) {
    throw new BackendError(400, {
      detail: `${field} is too long`,
      errors: [refusedMember(field, `${field} must be at most ${maxChars} characters`, 'too_long')],
    });
  }
  if (hasControlChar(trimmed)) {
    throw new BackendError(400, {
      detail: `${field} has control characters`,
      errors: [refusedMember(field, `${field} contains control characters`, 'invalid_characters')],
    });
  }
  return trimmed;
}

/** The SHA-256 of `text` in 64 lowercase hex digits (a stand-in hash without Web Crypto). */
async function hexDigest(text: string): Promise<string> {
  const data = new TextEncoder().encode(text);
  const subtle = (globalThis.crypto as { subtle?: SubtleCrypto } | undefined)?.subtle;
  if (subtle) {
    const hash = await subtle.digest('SHA-256', data);
    return [...new Uint8Array(hash)].map((byte) => byte.toString(16).padStart(2, '0')).join('');
  }
  let acc = 0x811c9dc5;
  for (const byte of data) acc = Math.imul(acc ^ byte, 0x01000193) >>> 0;
  return acc.toString(16).padStart(64, '0');
}

/** Deterministic non-PII hex digest matching the `sha256:<64-hex>` wire shape for memory tests. */
export async function digestRef(seed: string): Promise<string> {
  return `sha256:${await hexDigest(`fvoci:subject:${seed}`)}`;
}

/**
 * The reference of a mail address on the suppression list, in the server's shape
 * (`hmac-sha256:<64-hex>`): of the address trimmed and in lower case.
 */
export async function addressRefOf(address: string): Promise<string> {
  return `hmac-sha256:${await hexDigest(`fvoci:mail:${address.trim().toLowerCase()}`)}`;
}

/** How many entries a page of `query` holds at most. */
function limitOf(query: OperatorRegisterQuery): number {
  return Math.min(Math.max(query.limit ?? DEFAULT_LIMIT, 1), MAX_LIMIT);
}

/** `items` the latest first by `timeOf`, and then by id. */
function latestFirst<T extends { id: string }>(
  items: readonly T[],
  timeOf: (item: T) => number,
): T[] {
  return [...items].sort(
    (a, b) => timeOf(b) - timeOf(a) || (b.id > a.id ? 1 : b.id < a.id ? -1 : 0),
  );
}

/** The first `limit` of `rest`, and the cursor `cursorOf` writes of the last if more remain. */
function pageOf<T>(
  rest: readonly T[],
  limit: number,
  cursorOf: (item: T) => string,
): { entries: T[]; nextBefore?: string } {
  const page = rest.slice(0, limit).map(copy);
  const last = page[page.length - 1];
  return rest.length > limit && last
    ? { entries: page, nextBefore: cursorOf(last) }
    : { entries: page };
}

/**
 * One page of `items`, the latest first by `timeOf` and then by id, after the item
 * `query.before` names, as the server pages its registers.
 */
function pageByCursor<T extends { id: string }>(
  items: readonly T[],
  query: OperatorRegisterQuery,
  timeOf: (item: T) => number,
): { entries: T[]; nextBefore?: string } {
  const sorted = latestFirst(items, timeOf);
  let filtered = sorted;
  if (query.before) {
    const cursor = sorted.find((entry) => entry.id === query.before);
    if (!cursor) return { entries: [] };
    filtered = sorted.filter(
      (entry) =>
        timeOf(entry) < timeOf(cursor) ||
        (timeOf(entry) === timeOf(cursor) && entry.id < cursor.id),
    );
  }
  return pageOf(filtered, limitOf(query), (entry) => entry.id);
}

const PLACE = /^(-?\d+)\.([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/;

/**
 * One page of `items` in the order of `pageByCursor`, after the place `query.before`
 * names: `<time>.<id>`, as the server writes the cursor of the suppression list. A place
 * outlives the item it was taken from, so the next page reads on after that item goes.
 * Answers 400 for a `before` that is no such place.
 */
export function pageByPlace<T extends { id: string }>(
  items: readonly T[],
  query: OperatorRegisterQuery,
  timeOf: (item: T) => number,
): { entries: T[]; nextBefore?: string } {
  let rest = latestFirst(items, timeOf);
  if (query.before) {
    const place = PLACE.exec(query.before);
    const at = Number(place?.[1]);
    const id = place?.[2] ?? '';
    if (!Number.isSafeInteger(at) || id === '') {
      const detail = 'before must be a nextBefore of the list';
      throw new BackendError(400, {
        detail,
        errors: [{ parameter: 'before', detail, reason: 'invalid' }],
      });
    }
    rest = rest.filter((entry) => timeOf(entry) < at || (timeOf(entry) === at && entry.id < id));
  }
  return pageOf(rest, limitOf(query), (entry) => `${String(timeOf(entry))}.${entry.id}`);
}

/** One page of a register, the latest entry first. */
export function paginateByCursor<T extends { id: string; createdAt: number }>(
  items: readonly T[],
  query: OperatorRegisterQuery,
): { entries: T[]; nextBefore?: string } {
  return pageByCursor(items, query, (entry) => entry.createdAt);
}

/** Seeds realistic initial compliance register rows on a memory `World` once if empty. */
export function ensureSeedComplianceLogs(world: World, adminId: string): void {
  if (world.adminPrivilegeLog.length === 0) {
    world.adminPrivilegeLog.push({
      id: world.newId(),
      actorUserId: null,
      actorChannel: 'bootstrap',
      targetUserId: adminId,
      granted: true,
      reason: 'initial instance bootstrap administrator',
      clientIp: '127.0.0.1',
      createdAt: world.users.get(adminId)?.createdAt ?? world.now(),
    });
  }
  if (world.operatorAuditLog.length === 0) {
    world.operatorAuditLog.push({
      id: world.newId(),
      actorUserId: adminId,
      actorChannel: 'web_admin',
      clientIp: '127.0.0.1',
      userAgent: 'fvoci-memory',
      action: 'update_policies',
      subjectUserId: null,
      targetOrgId: null,
      reason: 'initial baseline policy verification',
      outcome: 'succeeded',
      detail: {
        termsVersion: world.policies.termsVersion,
        privacyVersion: world.policies.privacyVersion,
      },
      createdAt: world.now(),
      inspectedAt: null,
      inspectedBy: null,
    });
  }
}

/** Erases a waitlist entry from memory `world`, logging a 0%-PII destruction record. */
export async function eraseMemoryWaitlistEntry(
  world: World,
  actorUserId: string,
  entryId: string,
): Promise<boolean> {
  const idx = world.signupWaitlist.findIndex((e) => e.id === entryId);
  if (idx < 0) return false;
  const [removed] = world.signupWaitlist.splice(idx, 1);
  if (!removed) return false;
  world.privacyDestructionLog.push({
    id: world.newId(),
    // The row's random identifier, as the server digests it: one of the address would be
    // found again by hashing a guess.
    subjectRef: await digestRef(`waitlist:${removed.id}`),
    kind: 'waitlist_erased',
    actorChannel: 'web_admin',
    actorUserId,
    reason: 'waitlist_erasure',
    destroyedItems: { waitlistEntries: 1 },
    createdAt: world.now(),
  });
  return true;
}

export interface MemoryAuditOptions {
  subjectUserId?: string;
  targetOrgId?: string;
  outcome?: OperatorAuditEntry['outcome'];
  detail?: unknown;
}

/** Appends a memory operator audit log entry and returns it. */
export function recordMemoryAudit(
  world: World,
  actorUserId: string,
  action: string,
  reason: string,
  options: MemoryAuditOptions = {},
): OperatorAuditEntry {
  const entry: OperatorAuditEntry = {
    id: world.newId(),
    actorUserId,
    actorChannel: 'web_admin',
    clientIp: '127.0.0.1',
    userAgent: typeof navigator === 'undefined' ? 'memory-test' : navigator.userAgent,
    action,
    subjectUserId: options.subjectUserId ?? null,
    targetOrgId: options.targetOrgId ?? null,
    reason,
    outcome: options.outcome ?? 'succeeded',
    detail: options.detail ?? {},
    createdAt: world.now(),
    inspectedAt: null,
    inspectedBy: null,
  };
  world.operatorAuditLog.push(entry);
  return entry;
}

/** The counts of the operator's overview: accounts, organizations, audit and sign-ups. */
export function overviewOf(world: World): OperatorOverview {
  const liveUsers = [...world.users.values()].filter((user) => !isGone(user));
  const activeUserCount = liveUsers.filter((user) => user.deletedAt === undefined).length;
  const suspendedUserCount = liveUsers.filter(
    (user) => user.deletedAt === undefined && user.processingSuspendedAt !== undefined,
  ).length;
  const pendingDeletionUserCount = liveUsers.filter((user) => user.deletedAt !== undefined).length;
  const sharedOrgIds = new Set<string>();
  for (const user of liveUsers) {
    for (const org of sharedOrgsOf(world, user.id)) sharedOrgIds.add(org.id);
  }
  const uninspectedAuditCount = world.operatorAuditLog.filter(
    (entry) => entry.inspectedAt === null || entry.inspectedAt === undefined,
  ).length;
  const inspectedTimes = world.operatorAuditLog
    .map((entry) => entry.inspectedAt)
    .filter((t): t is number => typeof t === 'number');
  const lastAuditInspectedAt = inspectedTimes.length > 0 ? Math.max(...inspectedTimes) : null;
  const { termsVersion, privacyVersion, policyUpdatedAt = null } = world.policies;
  return {
    activeUserCount,
    suspendedUserCount,
    pendingDeletionUserCount,
    sharedOrganizationCount: sharedOrgIds.size,
    uninspectedAuditCount,
    lastAuditInspectedAt,
    termsVersion,
    privacyVersion,
    policyUpdatedAt,
    signupValve: world.signupValve.valve,
    waitlistCount: world.signupWaitlist.length,
  };
}

export function userSummaryOf(world: World, user: User): OperatorUserSummary {
  return {
    id: user.id,
    username: user.username,
    email: user.email,
    displayName: user.displayName,
    isAdmin: user.isAdmin === true,
    emailVerifiedAt: world.userEmailVerifiedAt.get(user.id) ?? null,
    createdAt: user.createdAt,
    deletedAt: user.deletedAt ?? null,
    deleteAfter: world.userDeleteAfter.get(user.id) ?? null,
    processingSuspendedAt: user.processingSuspendedAt ?? null,
    processingSuspendedReason: world.userSuspensionReason.get(user.id) ?? null,
    termsVersion: user.termsVersion ?? null,
    privacyVersion: user.privacyVersion ?? null,
    sharedOrganizations: sharedOrgsOf(world, user.id).map((org) => ({
      orgId: org.id,
      name: org.name,
      role: org.role,
    })),
  };
}

const STEP_UP_WINDOW_MS = 15 * 60 * 1000;

export function requireOperatorStepUp(world: World, userId: string): User {
  const user = world.users.get(userId);
  if (!user || isGone(user)) {
    throw new BackendError(401, { detail: 'no session' });
  }
  if (user.processingSuspendedAt !== undefined) {
    throw new BackendError(403, {
      reason: 'processing_suspended',
      detail: 'processing is suspended for this account',
    });
  }
  if (user.isAdmin !== true) {
    throw new BackendError(403, {
      reason: 'admin_required',
      detail: 'only an administrator of the instance may do this',
    });
  }
  const confirmedAt = world.passwordConfirmedAt.get(userId);
  if (confirmedAt === undefined || world.now() - confirmedAt > STEP_UP_WINDOW_MS) {
    throw new BackendError(403, {
      reason: 'password_confirmation_required',
      detail: 'recent password confirmation is required for operator endpoints',
    });
  }
  return user;
}

export function deleteMemoryFeedback(world: World, feedbackId: string): boolean {
  const idx = world.feedbackSubmissions.findIndex((e) => e.id === feedbackId);
  if (idx < 0) return false;
  world.feedbackSubmissions.splice(idx, 1);
  return true;
}

/** Permanently purges a pending-deletion organization and records destruction and audit rows. */
export async function purgeMemoryOrganization(
  world: World,
  actorUserId: string,
  orgId: string,
  reason: string,
): Promise<void> {
  const trimmed = orgId.trim();
  if (!world.pendingOrgDeletions.has(trimmed)) {
    throw new BackendError(404, { detail: 'no such organization waiting to be deleted' });
  }
  world.pendingOrgDeletions.delete(trimmed);
  world.purgedOrgIds.add(trimmed);
  world.orgSsoRequired.delete(trimmed);
  world.secretAccountingOrgs.delete(trimmed);
  for (const [uid, list] of world.organizations) {
    world.organizations.set(
      uid,
      list.filter((org) => org.id !== trimmed),
    );
  }
  const sharedOrgId = world.workspace.orgId ?? MEMORY_SHARED_ORG_ID;
  if (world.workspace.id !== '' && sharedOrgId === trimmed) {
    const purgedWorkspaceId = world.workspace.id;
    world.workspaceMembers.clear();
    world.workspaceGuests.clear();
    for (const [cid, container] of [...world.containers.entries()]) {
      if (container.workspaceId !== purgedWorkspaceId) continue;
      world.containers.delete(cid);
      world.members.delete(cid);
      world.publicLinks.delete(cid);
      world.publicSites.delete(cid);
      for (const [bid, block] of [...world.blocks.entries()]) {
        if (block.containerId === cid) world.blocks.delete(bid);
      }
      for (const [fid, file] of [...world.files.entries()]) {
        if (file.containerId === cid) world.files.delete(fid);
      }
    }
    for (const [uid, categories] of world.categories) {
      world.categories.set(
        uid,
        categories.filter((category) => category.workspaceId !== purgedWorkspaceId),
      );
    }
  }
  const subjectRef = await digestRef(`org:${trimmed}`);
  world.privacyDestructionLog.push({
    id: world.newId(),
    subjectRef,
    kind: 'org_purged_operator',
    actorChannel: 'web_admin',
    actorUserId,
    reason,
    destroyedItems: { organization: 1 },
    createdAt: world.now(),
  });
  recordMemoryAudit(world, actorUserId, 'org_purged', reason, {
    targetOrgId: trimmed,
    detail: { subjectRef },
  });
}

/** Grants or revokes instance admin on `targetUserId`, enforcing the `last_admin` invariant. */
export function setMemoryUserAdmin(
  world: World,
  actorUserId: string,
  targetUserId: string,
  isAdmin: boolean,
): User {
  const actor = world.users.get(actorUserId);
  if (!actor || isGone(actor)) throw new BackendError(401, { detail: 'no session' });
  if (actor.isAdmin !== true) {
    throw new BackendError(403, {
      reason: 'admin_required',
      detail: 'only an administrator of the instance may do this',
    });
  }
  const target = world.users.get(targetUserId);
  if (!target || isGone(target)) throw new BackendError(404, { detail: 'no such user' });
  const otherAdmins = [...world.users.values()].filter(
    (u) =>
      u.id !== targetUserId &&
      !isGone(u) &&
      u.deletedAt === undefined &&
      u.processingSuspendedAt === undefined &&
      u.isAdmin === true,
  ).length;
  if (!isAdmin && target.isAdmin === true && otherAdmins === 0) {
    throw new BackendError(409, {
      reason: 'last_admin',
      detail: 'the instance must keep an administrator',
    });
  }
  target.isAdmin = isAdmin;
  world.adminPrivilegeLog.push({
    id: world.newId(),
    actorUserId,
    actorChannel: 'web_admin',
    targetUserId,
    granted: isAdmin,
    reason: 'instance admin role updated',
    clientIp: '127.0.0.1',
    createdAt: world.now(),
  });
  return copy(target);
}
