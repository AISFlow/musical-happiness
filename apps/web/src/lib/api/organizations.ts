/**
 * The organization's administration on the server (`/org/{orgId}/…`) and the
 * audit log of a workspace (`/w/{workspaceId}/audit`). Members are read one
 * cursor page at a time; a record list is its newest {@link RECENT_RECORDS}.
 */
import { isBackendError } from '../state/backend.ts';
import type {
  AuditRecord,
  Organization,
  OrganizationPatch,
  Organizations,
  OrgMembersPage,
  OrgMembersQuery,
  OrgRole,
  OrgWorkspace,
} from '../state/organization.ts';

import type { OrgApiTokens } from '../state/api-tokens.ts';

import type { OrgAi } from '../state/assistant.ts';
import type { OrgUsage, PlanQuote, PlanQuoteRequest } from '../state/plan-types.ts';
import type { OrgGeo } from '../state/trip-types.ts';
import type { OrgEmbeddings } from '../state/org-embeddings.ts';
import type { OrgWebhooks } from '../state/org-webhooks.ts';

import { ServerOrgAi } from './ai.ts';
import { ServerOrgApiTokens } from './api-tokens.ts';
import { dispositionName } from './download.ts';
import { lazyClient } from './lazy-client.ts';
import { ServerOrgGeo } from './org-geo.ts';
import { ServerOrgWebhooks } from './org-webhooks.ts';
import { personNameOf, workspaceOf, type Schemas } from './convert.ts';
import type { Http } from './http.ts';
import {
  safeOidcAuthorizationUrl,
  type DomainVerificationMethod,
  type OidcProvider,
  type OidcSettings,
  type OrgVerifiedDomain,
} from '../state/oidc.ts';
import type { WorkspaceInfo } from '../state/workspace-types.ts';

/** How many of the newest audit records a screen shows: one page of that many. */
const RECENT_RECORDS = { page: 0, perPage: 200 };

export class ServerOrganizations implements Organizations {
  readonly #http: Http;
  readonly apiTokens: OrgApiTokens;
  readonly ai: OrgAi;
  readonly geo: OrgGeo;
  readonly webhooks: OrgWebhooks;
  readonly embeddings: () => Promise<OrgEmbeddings>;

  constructor(http: Http) {
    this.#http = http;
    this.apiTokens = new ServerOrgApiTokens(http);
    this.ai = new ServerOrgAi(http);
    this.geo = new ServerOrgGeo(http);
    this.webhooks = new ServerOrgWebhooks(http);
    this.embeddings = lazyClient(() =>
      import('./org-embeddings.ts').then(
        ({ ServerOrgEmbeddings }) => new ServerOrgEmbeddings(http),
      ),
    );
  }

  async administered(workspaces: readonly WorkspaceInfo[]): Promise<string | undefined> {
    // Personal spaces have no org admin screen, and SSO-locked workspaces cannot open in this session.
    const candidateIds = new Set(
      workspaces
        .filter((workspace) => workspace.kind !== 'personal' && !workspace.ssoRequired)
        .flatMap((workspace) => (workspace.orgId ? [workspace.orgId] : [])),
    );
    if (candidateIds.size === 0) return undefined;
    const listed = await this.#http.request<Schemas['UserOrganization'][]>(
      '/api/v1/users/me/organizations',
    );
    const adminIds = new Set(listed.filter((org) => org.role === 'admin').map((org) => org.id));
    for (const orgId of candidateIds) {
      if (adminIds.has(orgId)) return orgId;
    }
    return undefined;
  }

  async createOrganization(name: string): Promise<WorkspaceInfo> {
    const json: Schemas['NewOrganization'] = { name };
    const made = await this.#http.request<Schemas['UserWorkspace']>(
      '/api/v1/org',
      {},
      { method: 'POST', json },
    );
    return workspaceOf(made);
  }

  usage(orgId: string): Promise<OrgUsage> {
    return this.#http.request<Schemas['OrgUsage']>('/api/v1/org/{orgId}/usage', { orgId });
  }

  quotePlan(orgId: string, request: PlanQuoteRequest): Promise<PlanQuote> {
    const json: Schemas['PlanQuoteRequest'] = {
      tier: request.tier,
      billingMode: request.billingMode,
      ...(request.seats !== undefined ? { seats: request.seats } : {}),
    };
    return this.#http.request<Schemas['PlanQuote']>(
      '/api/v1/org/{orgId}/plan-quote',
      { orgId },
      { method: 'POST', json },
    );
  }

  organization(orgId: string): Promise<Organization> {
    return this.#http.request<Schemas['Organization']>('/api/v1/org/{orgId}', { orgId });
  }

  async oidcProvider(orgId: string): Promise<OidcProvider | undefined> {
    try {
      return await this.#http.request<Schemas['OidcProvider']>('/api/v1/org/{orgId}/oidc', {
        orgId,
      });
    } catch (error) {
      if (isBackendError(error) && error.status === 404) return undefined;
      throw error;
    }
  }

  saveOidcProvider(orgId: string, settings: OidcSettings): Promise<OidcProvider> {
    const json: Schemas['OidcProviderSettings'] = settings;
    return this.#http.request<Schemas['OidcProvider']>(
      '/api/v1/org/{orgId}/oidc',
      { orgId },
      { method: 'PUT', json },
    );
  }

  async deleteOidcProvider(orgId: string): Promise<void> {
    await this.#http.request('/api/v1/org/{orgId}/oidc', { orgId }, { method: 'DELETE' });
  }

  async discardOidcPending(orgId: string): Promise<void> {
    await this.#http.request('/api/v1/org/{orgId}/oidc/pending', { orgId }, { method: 'DELETE' });
  }

  async endOidcFormer(orgId: string, createdAt: number): Promise<void> {
    const json: Schemas['OidcFormerProviderEnd'] = { createdAt };
    await this.#http.request(
      '/api/v1/org/{orgId}/oidc/former',
      { orgId },
      { method: 'DELETE', json },
    );
  }

  async startOidcTrial(orgId: string): Promise<string> {
    const started = await this.#http.request<Schemas['OidcStart']>(
      '/api/v1/org/{orgId}/oidc/pending/sign-in',
      { orgId },
      { method: 'POST' },
    );
    return safeOidcAuthorizationUrl(started.authorizationUrl);
  }

  oidcDomains(orgId: string): Promise<OrgVerifiedDomain[]> {
    return this.#http.request<Schemas['OrgVerifiedDomain'][]>('/api/v1/org/{orgId}/oidc/domains', {
      orgId,
    });
  }

  claimOidcDomain(orgId: string, domain: string): Promise<OrgVerifiedDomain> {
    const json: Schemas['NewOrgVerifiedDomain'] = { domain };
    return this.#http.request<Schemas['OrgVerifiedDomain']>(
      '/api/v1/org/{orgId}/oidc/domains',
      { orgId },
      { method: 'POST', json },
    );
  }

  verifyOidcDomain(orgId: string, domainId: string): Promise<OrgVerifiedDomain> {
    const method: DomainVerificationMethod = 'dns_txt';
    const json: Schemas['VerifyOrgDomainRequest'] = { method };
    return this.#http.request<Schemas['OrgVerifiedDomain']>(
      '/api/v1/org/{orgId}/oidc/domains/{domainId}/verify',
      { orgId, domainId },
      { method: 'POST', json },
    );
  }

  async deleteOidcDomain(orgId: string, domainId: string): Promise<void> {
    await this.#http.request(
      '/api/v1/org/{orgId}/oidc/domains/{domainId}',
      { orgId, domainId },
      { method: 'DELETE' },
    );
  }

  changeOrganization(orgId: string, patch: OrganizationPatch): Promise<Organization> {
    const json: Schemas['OrganizationPatch'] = patch;
    return this.#http.request<Schemas['Organization']>(
      '/api/v1/org/{orgId}',
      { orgId },
      { method: 'PATCH', json },
    );
  }

  /** One cursor-paged slice of members, optionally narrowed by server-side search `q`. */
  async members(orgId: string, query: OrgMembersQuery = {}): Promise<OrgMembersPage> {
    const trimmedQ = query.q?.trim();
    const params: Record<string, string | number> = {};
    if (query.cursor) params.cursor = query.cursor;
    if (trimmedQ) params.q = trimmedQ;
    if (query.perPage !== undefined) params.perPage = query.perPage;
    const page = await this.#http.request<Schemas['OrgMembersPage']>(
      '/api/v1/org/{orgId}/members',
      { orgId },
      Object.keys(params).length > 0 ? { query: params } : {},
    );
    return {
      members: page.members.map((member) => ({
        userId: member.userId,
        username: member.username,
        displayName: member.displayName,
        name: personNameOf(member),
        role: member.role,
      })),
      nextCursor: page.nextCursor,
    };
  }

  async setRole(orgId: string, userId: string, role: OrgRole): Promise<void> {
    const json: Schemas['OrgRoleChange'] = { role };
    await this.#http.request(
      '/api/v1/org/{orgId}/members/{userId}/role',
      { orgId, userId },
      { method: 'PUT', json },
    );
  }

  async removeMember(orgId: string, userId: string): Promise<void> {
    await this.#http.request(
      '/api/v1/org/{orgId}/members/{userId}',
      { orgId, userId },
      { method: 'DELETE' },
    );
  }

  workspaces(orgId: string): Promise<OrgWorkspace[]> {
    return this.#http.request<Schemas['OrgWorkspace'][]>('/api/v1/org/{orgId}/workspaces', {
      orgId,
    });
  }

  createWorkspace(orgId: string, name: string): Promise<OrgWorkspace> {
    const json: Schemas['WorkspaceName'] = { name };
    return this.#http.request<Schemas['OrgWorkspace']>(
      '/api/v1/org/{orgId}/workspaces',
      { orgId },
      { method: 'POST', json },
    );
  }

  renameWorkspace(orgId: string, workspaceId: string, name: string): Promise<OrgWorkspace> {
    const json: Schemas['WorkspaceName'] = { name };
    return this.#http.request<Schemas['OrgWorkspace']>(
      '/api/v1/org/{orgId}/workspaces/{workspaceId}',
      { orgId, workspaceId },
      { method: 'PATCH', json },
    );
  }

  async deleteWorkspace(orgId: string, workspaceId: string): Promise<void> {
    await this.#http.request(
      '/api/v1/org/{orgId}/workspaces/{workspaceId}',
      { orgId, workspaceId },
      { method: 'DELETE' },
    );
  }

  restoreWorkspace(orgId: string, workspaceId: string): Promise<OrgWorkspace> {
    return this.#step(orgId, workspaceId, '/api/v1/org/{orgId}/workspaces/{workspaceId}/restore');
  }

  joinWorkspace(orgId: string, workspaceId: string): Promise<OrgWorkspace> {
    return this.#step(orgId, workspaceId, '/api/v1/org/{orgId}/workspaces/{workspaceId}/join');
  }

  leaveWorkspace(orgId: string, workspaceId: string): Promise<OrgWorkspace> {
    return this.#step(orgId, workspaceId, '/api/v1/org/{orgId}/workspaces/{workspaceId}/leave');
  }

  records(orgId: string): Promise<AuditRecord[]> {
    return this.#http.request<Schemas['AuditRecord'][]>(
      '/api/v1/org/{orgId}/audit',
      { orgId },
      { query: RECENT_RECORDS },
    );
  }

  async exportAudit(orgId: string): Promise<{ bytes: Blob; name: string }> {
    const response = await this.#http.respond('/api/v1/org/{orgId}/audit/export', { orgId });
    const name =
      dispositionName(response.headers.get('Content-Disposition')) ?? `audit-log-${orgId}.jsonl`;
    return { bytes: await response.blob(), name };
  }

  async requestEduVerification(orgId: string, email: string, language: string): Promise<void> {
    const json: Schemas['RequestEduVerification'] = { email, language };
    await this.#http.request(
      '/api/v1/org/{orgId}/edu-verification',
      { orgId },
      { method: 'POST', json },
    );
  }

  workspaceRecords(workspaceId: string): Promise<AuditRecord[]> {
    return this.#http.request<Schemas['AuditRecord'][]>(
      '/api/v1/w/{workspaceId}/audit',
      { workspaceId },
      { query: RECENT_RECORDS },
    );
  }

  #step(
    orgId: string,
    workspaceId: string,
    path:
      | '/api/v1/org/{orgId}/workspaces/{workspaceId}/restore'
      | '/api/v1/org/{orgId}/workspaces/{workspaceId}/join'
      | '/api/v1/org/{orgId}/workspaces/{workspaceId}/leave',
  ): Promise<OrgWorkspace> {
    return this.#http.request<Schemas['OrgWorkspace']>(
      path,
      { orgId, workspaceId },
      { method: 'POST' },
    );
  }
}
