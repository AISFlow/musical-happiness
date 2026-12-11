/**
 * In-memory operator OpenCode written approval state for `MemoryOperatorAdmin`.
 */
import type {
  OpencodeApprovalRecord,
  OperatorOpencodeApproval,
  OperatorOpencodeApprovalRequest,
} from '../assistant.ts';

import { checkTextField, REASON_MAX_CHARS } from './operator-shared.ts';
import type { World } from './world.ts';

export function opencodeApprovalOf(
  approvals: Map<string, OpencodeApprovalRecord>,
  org: { id: string; name: string },
): OperatorOpencodeApproval {
  const approval = approvals.get(org.id);
  return {
    orgId: org.id,
    name: org.name,
    isInstanceOrg: false,
    allowed: approval?.active === true,
    ...(approval ? { approval: { ...approval } } : {}),
  };
}

export function setOpencodeApproval(
  approvals: Map<string, OpencodeApprovalRecord>,
  world: World,
  org: { id: string; name: string },
  userId: string,
  request: OperatorOpencodeApprovalRequest,
): { reason: string; view: OperatorOpencodeApproval; detail: Record<string, unknown> } {
  const reason = checkTextField('reason', request.reason, REASON_MAX_CHARS, true);
  const reference = checkTextField('reference', request.reference, 200, true);
  const today = new Date(world.now()).toISOString().slice(0, 10);
  const active = request.approvedOn <= today && (!request.expiresOn || request.expiresOn >= today);
  const record: OpencodeApprovalRecord = {
    reference,
    approvedOn: request.approvedOn,
    ...(request.expiresOn ? { expiresOn: request.expiresOn } : {}),
    recordedBy: userId,
    recordedAt: world.now(),
    active,
  };
  approvals.set(org.id, record);
  return {
    reason,
    view: opencodeApprovalOf(approvals, org),
    detail: { reference, approvedOn: request.approvedOn, expiresOn: request.expiresOn ?? null },
  };
}

export function withdrawOpencodeApproval(
  approvals: Map<string, OpencodeApprovalRecord>,
  org: { id: string; name: string },
  reason: string,
): { reason: string; view: OperatorOpencodeApproval } {
  const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
  approvals.delete(org.id);
  return { reason: validReason, view: opencodeApprovalOf(approvals, org) };
}
