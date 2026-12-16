/**
 * Helpers for the WebDAV device tokens settings section: canonical mount URLs, localized
 * capability labels, and refusal translation mapped from server status/reason codes.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/backend.ts';
import type { DavTokenAccess, DavTokenScope } from '$lib/state/dav-tokens.ts';
import { isPasswordSignInRequired } from '$lib/state/problems.ts';

/** Canonical WebDAV root URL for either the personal space or a single workspace. */
export function davRootUrl(origin: string, workspaceId: string | undefined): string {
  const base = origin.replace(/\/+$/, '');
  return workspaceId
    ? `${base}/dav/w/${encodeURIComponent(workspaceId)}/`
    : `${base}/dav/personal/`;
}

/** Canonical WebDAV Markdown Vault URL for either the personal space or a single workspace. */
export function davVaultUrl(origin: string, workspaceId: string | undefined): string {
  const base = origin.replace(/\/+$/, '');
  return workspaceId
    ? `${base}/dav/vault/w/${encodeURIComponent(workspaceId)}/`
    : `${base}/dav/vault/personal/`;
}

/** Localized capability summary for a device token's granted scopes and access mode. */
export function davScopesLabel(
  scopes: readonly DavTokenScope[],
  access: DavTokenAccess = 'read_write',
): string {
  const parts: string[] = [];
  if (scopes.includes('dav')) {
    parts.push(m.account_dav_tokens_scope_dav());
    if (access === 'read_only') parts.push(m.account_dav_tokens_access_read_only());
  }
  if (scopes.includes('library_sync')) parts.push(m.account_dav_tokens_scope_library_sync());
  return parts.join(' · ');
}

export interface DavTokenProblem {
  text: string;
  field: 'name' | undefined;
}

/** Translates a backend refusal from `/users/me/dav-tokens` into localized copy. */
export function davTokenProblemOf(error: unknown): DavTokenProblem {
  // A token of the own space takes a session that showed the password.
  if (isPasswordSignInRequired(error)) {
    return { text: m.own_space_locked_title(), field: undefined };
  }
  if (!isBackendError(error)) return { text: m.account_failed(), field: undefined };
  if (error.reason === 'api_tokens_disallowed') {
    return { text: m.account_dav_tokens_disallowed(), field: undefined };
  }
  if (error.reason === 'too_many_api_tokens') {
    return { text: m.account_api_tokens_too_many(), field: undefined };
  }
  if (error.reason === 'plan_limit') {
    return { text: m.account_api_tokens_plan_limit(), field: undefined };
  }
  if (error.status === 429) return { text: m.account_rate_limited(), field: undefined };
  if (error.status === 400 && error.refusalAt('/name')) {
    return { text: m.account_api_tokens_name_invalid(), field: 'name' };
  }
  if (error.status === 400 && error.refusalAt('/workspaceId')) {
    return { text: m.account_api_tokens_workspaces_invalid(), field: undefined };
  }
  return { text: m.account_failed(), field: undefined };
}
