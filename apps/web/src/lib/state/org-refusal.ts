/** Refusal codes surfaced on the `/org/<orgId>` administration screen. */
import { isBackendError } from './backend.ts';

/** Why a change was refused, as the screen tells it. */
export type OrgRefusal =
  | 'name_taken'
  | 'default_workspace'
  | 'last_org_admin'
  | 'cannot_remove_self'
  | 'last_instance_admin'
  | 'sole_org_admin'
  | 'alone_in_organization'
  | 'not_found'
  | 'failed';

export function refusalOf(error: unknown): OrgRefusal {
  if (!isBackendError(error)) return 'failed';
  switch (error.reason) {
    case 'workspace_name_taken':
      return 'name_taken';
    case 'default_workspace':
      return 'default_workspace';
    case 'last_org_admin':
      return 'last_org_admin';
    case 'cannot_remove_self':
      return 'cannot_remove_self';
    case 'last_instance_admin':
      return 'last_instance_admin';
    case 'sole_org_admin':
      return 'sole_org_admin';
    case 'alone_in_organization':
      return 'alone_in_organization';
    default:
      return error.status === 404 ? 'not_found' : 'failed';
  }
}
