/**
 * An organization's deletion as the server writes it (`OrgDeletion`), for the
 * administrator's list of those that wait (`Account.orgDeletionsWaiting`, read as
 * the shell starts) and the organization screen (`security.ts`).
 */
import type { OrgDeletion } from '../state/security.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';

export function orgDeletionOf(deletion: Schemas['OrgDeletion']): OrgDeletion {
  return {
    orgId: deletion.orgId,
    name: deletion.name,
    graceDays: deletion.graceDays,
    requirePasskey: deletion.requirePasskey,
    ...(deletion.refusal ? { refusal: deletion.refusal } : {}),
    ...(deletion.scheduled
      ? {
          scheduled: {
            requestedAt: deletion.scheduled.requestedAt,
            purgeAfter: deletion.scheduled.purgeAfter,
            ...(deletion.scheduled.requestedBy
              ? { requestedBy: deletion.scheduled.requestedBy }
              : {}),
          },
        }
      : {}),
  };
}

/** The organizations the reader administers that wait to be deleted, the soonest first. */
export async function orgDeletionsWaiting(http: Http): Promise<OrgDeletion[]> {
  const waiting = await http.request<Schemas['OrgDeletion'][]>(
    '/api/v1/users/me/organization-deletions',
  );
  return waiting.map(orgDeletionOf);
}
