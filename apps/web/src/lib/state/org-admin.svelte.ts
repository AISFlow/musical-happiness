/**
 * The organization screen's state: the organization, its workspaces, its
 * members and its records, read together and read again after each change,
 * which the server answers for. A refusal is kept to be told (`refusal`); the
 * lists stay as they were.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { OrgAiChange, OrgAiSettings, OrgAiTest, OrgAiTestInput } from './assistant.ts';
import type { OrgUsage, PlanQuote, PlanQuoteRequest } from './plan-types.ts';
import type { OrgGeoChange, OrgGeoSettings } from './trip-types.ts';
import type { MemberApiToken } from './api-tokens.ts';
import type {
  OrgEmbeddingsChange,
  OrgEmbeddingsSettings,
  OrgEmbeddingsTest,
} from './org-embeddings.ts';
import type { OrgWebhooks } from './org-webhooks.ts';
import { isBackendError, isSignedOut, ssoOrgOf } from './backend.ts';
import { noteCopyOut } from './copy-out.svelte.ts';
import type { OidcProvider, OidcSettings, OrgVerifiedDomain } from './oidc.ts';
import type {
  AuditRecord,
  Organization,
  Organizations,
  OrgMember,
  OrgRole,
  OrgWorkspace,
} from './organization.ts';

/**
 * `sso`: the organization takes no password and the session was made another
 * way; it opens by signing in through its single sign-on, not by asking again.
 */
type OrgStatus = 'loading' | 'ready' | 'missing' | 'sso' | 'failed';

/**
 * What the page around the screen is told: the workspace's `report` and cache
 * eviction, and the name the organization was given here, for the names the
 * rest of the app shows (`OrganizationNames`).
 */
interface Shell {
  report(action: 'load', error: unknown): void;
  evictWorkspace?(workspaceId: string): void;
  evictOrg?(orgId: string): void;
  reloadWorkspaces?(): Promise<void> | void;
  renamedOrganization?(orgId: string, name: string): void;
}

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

export class OrgAdmin {
  readonly orgId: string;
  readonly #api: Organizations;

  status = $state<OrgStatus>('loading');
  organization = $state.raw<Organization | undefined>(undefined);
  workspaces = $state.raw<OrgWorkspace[]>([]);
  members = $state.raw<OrgMember[]>([]);
  membersNextCursor = $state<string | null>(null);
  membersQuery = $state('');
  membersLoading = $state(false);
  membersError = $state(false);
  /** Incremented only when membership mutates (removal) so usage refreshes without remounting on search/paging. */
  membersRevision = $state(0);
  /** Every member seen across loaded pages so API tokens keep owner display names during filtered searches. */
  readonly knownMembers = new SvelteMap<string, OrgMember>();
  records = $state.raw<AuditRecord[]>([]);
  /** What the last change came to when it was refused; undefined after one that was not. */
  refusal = $state<OrgRefusal | undefined>(undefined);
  /** A change is under way. */
  busy = $state(false);
  /**
   * The organization takes its single sign-on alone (`ssoRequired`), as its
   * provider was last read or saved here; false until then. Only then do
   * personal API tokens wait for its leave (`allowApiTokens`): elsewhere they
   * open it as any session does.
   */
  ssoRequired = $state(false);
  /** Whether the organization's resolved plan permits audit-log export, as last read. */
  canExportAuditLog = $state(false);
  /** The records were not read again after the audit log was saved (`reloadRecords`). */
  recordsStale = $state(false);

  readonly #shell: Shell | undefined;
  #loadSeq = 0;
  #membersSeq = 0;
  #recordsSeq = 0;
  #usageSeq = 0;

  /**
   * `shell` is told of a read refused because the session is over: one that
   * ended with what was changed here (the provider it was made through,
   * removed or given another issuer), for the page to go to signing in.
   */
  constructor(api: Organizations, orgId: string, shell?: Shell) {
    this.#api = api;
    this.orgId = orgId;
    this.#shell = shell;
  }

  readonly inUse = $derived(
    this.workspaces.filter((workspace) => workspace.deletedAt === undefined),
  );
  readonly inTheTrash = $derived(
    this.workspaces.filter((workspace) => workspace.deletedAt !== undefined),
  );

  #rememberMembers(items: readonly OrgMember[]): void {
    for (const member of items) this.knownMembers.set(member.userId, member);
  }

  async load(): Promise<void> {
    const loadSeq = ++this.#loadSeq;
    const membersSeq = ++this.#membersSeq;
    const recordsSeq = ++this.#recordsSeq;
    const q = this.membersQuery.trim();
    try {
      const [organization, workspaces, memberPage, records] = await Promise.all([
        this.#api.organization(this.orgId),
        this.#api.workspaces(this.orgId),
        this.#api.members(this.orgId, q ? { q } : undefined),
        this.#api.records(this.orgId),
      ]);
      if (loadSeq === this.#loadSeq) {
        this.organization = organization;
        noteCopyOut(organization.id, organization.allowCopyOut);
        this.workspaces = workspaces;
        this.status = 'ready';
      }
      if (membersSeq === this.#membersSeq) {
        this.members = memberPage.members;
        this.membersNextCursor = memberPage.nextCursor;
        this.membersError = false;
        this.membersLoading = false;
        this.#rememberMembers(memberPage.members);
      }
      if (recordsSeq === this.#recordsSeq) [this.records, this.recordsStale] = [records, false];
    } catch (error) {
      if (loadSeq !== this.#loadSeq) return;
      if (ssoOrgOf(error) !== undefined) {
        this.status = 'sso';
        this.#shell?.evictOrg?.(this.orgId);
        return;
      }
      if (isBackendError(error) && (error.status === 403 || error.status === 404)) {
        this.#shell?.evictOrg?.(this.orgId);
      }
      this.status = isBackendError(error) && error.status === 404 ? 'missing' : 'failed';
      if (this.status === 'failed' && isSignedOut(error)) this.#shell?.report('load', error);
    }
  }

  async #readMembers(append: boolean, query?: { cursor?: string; q?: string }): Promise<void> {
    const seq = ++this.#membersSeq;
    this.membersLoading = true;
    this.membersError = false;
    try {
      const page = await this.#api.members(this.orgId, query);
      if (seq !== this.#membersSeq) return;
      if (append) {
        const seen: Record<string, true> = Object.create(null) as Record<string, true>;
        for (const existing of this.members) seen[existing.userId] = true;
        this.members = [...this.members, ...page.members.filter((m) => !seen[m.userId])];
      } else {
        this.members = page.members;
      }
      this.membersNextCursor = page.nextCursor;
      this.#rememberMembers(page.members);
    } catch (error) {
      if (seq !== this.#membersSeq) return;
      this.membersError = true;
      if (isSignedOut(error)) this.#shell?.report('load', error);
    } finally {
      if (seq === this.#membersSeq) this.membersLoading = false;
    }
  }

  /** Searches members on the server, resetting to the first cursor page. */
  searchMembers(query: string): Promise<void> {
    this.membersQuery = query;
    const q = query.trim();
    return this.#readMembers(false, q ? { q } : undefined);
  }

  /** Loads the next cursor page of members and appends unique rows. */
  loadMoreMembers(): Promise<void> {
    const cursor = this.membersNextCursor;
    if (!cursor || this.membersLoading) return Promise.resolve();
    const q = this.membersQuery.trim();
    return this.#readMembers(true, { cursor, ...(q ? { q } : {}) });
  }

  /** Does `step`, then reads everything again however it ended: the records name what changed. */
  async #reading<T>(step: () => Promise<T>): Promise<T> {
    try {
      return await step();
    } finally {
      await this.load();
    }
  }

  /** Runs a change, then reads everything again. False when it was refused. */
  async #change(step: () => Promise<unknown>): Promise<boolean> {
    if (this.busy) return false;
    this.busy = true;
    try {
      await step();
      this.refusal = undefined;
      return true;
    } catch (error) {
      this.refusal = refusalOf(error);
      return false;
    } finally {
      await this.load();
      this.busy = false;
    }
  }

  createWorkspace(name: string): Promise<boolean> {
    return this.#change(async () => {
      await this.#api.createWorkspace(this.orgId, name);
      await this.#shell?.reloadWorkspaces?.();
    });
  }

  async oidcProvider(): Promise<OidcProvider | undefined> {
    const provider = await this.#api.oidcProvider(this.orgId);
    this.ssoRequired = provider?.ssoRequired === true;
    return provider;
  }

  saveOidcProvider(settings: OidcSettings): Promise<OidcProvider> {
    return this.#reading(async () => {
      const saved = await this.#api.saveOidcProvider(this.orgId, settings);
      this.ssoRequired = saved.ssoRequired;
      this.#shell?.evictOrg?.(this.orgId);
      return saved;
    });
  }

  deleteOidcProvider(): Promise<void> {
    return this.#reading(async () => {
      await this.#api.deleteOidcProvider(this.orgId);
      this.ssoRequired = false;
      this.#shell?.evictOrg?.(this.orgId);
    });
  }

  discardOidcPending(): Promise<void> {
    return this.#reading(() => this.#api.discardOidcPending(this.orgId));
  }

  endOidcFormer(createdAt: number): Promise<void> {
    return this.#reading(async () => {
      await this.#api.endOidcFormer(this.orgId, createdAt);
      this.#shell?.evictOrg?.(this.orgId);
    });
  }

  /** The address of the provider for a sign-in through the pending settings. */
  startOidcTrial(): Promise<string> {
    return this.#api.startOidcTrial(this.orgId);
  }

  oidcDomains(): Promise<OrgVerifiedDomain[]> {
    return this.#api.oidcDomains(this.orgId);
  }

  claimOidcDomain(domain: string): Promise<OrgVerifiedDomain> {
    return this.#api.claimOidcDomain(this.orgId, domain);
  }

  verifyOidcDomain(domainId: string): Promise<OrgVerifiedDomain> {
    return this.#api.verifyOidcDomain(this.orgId, domainId);
  }

  deleteOidcDomain(domainId: string): Promise<void> {
    return this.#api.deleteOidcDomain(this.orgId, domainId);
  }

  renameWorkspace(workspaceId: string, name: string): Promise<boolean> {
    return this.#change(async () => {
      await this.#api.renameWorkspace(this.orgId, workspaceId, name);
      await this.#shell?.reloadWorkspaces?.();
    });
  }

  deleteWorkspace(workspaceId: string): Promise<boolean> {
    return this.#change(async () => {
      await this.#api.deleteWorkspace(this.orgId, workspaceId);
      this.#shell?.evictWorkspace?.(workspaceId);
      await this.#shell?.reloadWorkspaces?.();
    });
  }

  restoreWorkspace(workspaceId: string): Promise<boolean> {
    return this.#change(async () => {
      await this.#api.restoreWorkspace(this.orgId, workspaceId);
      await this.#shell?.reloadWorkspaces?.();
    });
  }

  joinWorkspace(workspaceId: string): Promise<boolean> {
    return this.#change(async () => {
      await this.#api.joinWorkspace(this.orgId, workspaceId);
      await this.#shell?.reloadWorkspaces?.();
    });
  }

  leaveWorkspace(workspaceId: string): Promise<boolean> {
    return this.#change(async () => {
      await this.#api.leaveWorkspace(this.orgId, workspaceId);
      this.#shell?.evictWorkspace?.(workspaceId);
      await this.#shell?.reloadWorkspaces?.();
    });
  }

  setRole(userId: string, role: OrgRole): Promise<boolean> {
    return this.#change(async () => {
      await this.#api.setRole(this.orgId, userId, role);
      this.#shell?.evictOrg?.(this.orgId);
    });
  }

  removeMember(userId: string): Promise<boolean> {
    return this.#change(async () => {
      await this.#api.removeMember(this.orgId, userId);
      this.membersRevision += 1;
      this.#shell?.evictOrg?.(this.orgId);
    });
  }

  /** Gives the organization another name; empty leaves it unnamed. */
  async rename(name: string): Promise<boolean> {
    const done = await this.#change(() =>
      this.#api.changeOrganization(this.orgId, { name: name.trim() }),
    );
    const named = this.organization?.name;
    if (done && named !== undefined) this.#shell?.renamedOrganization?.(this.orgId, named);
    return done;
  }

  setPublicLinks(on: boolean): Promise<boolean> {
    return this.#change(() => this.#api.changeOrganization(this.orgId, { publicLinks: on }));
  }

  setAllowCopyOut(on: boolean): Promise<boolean> {
    return this.#change(() => this.#api.changeOrganization(this.orgId, { allowCopyOut: on }));
  }

  setAllowApiTokens(on: boolean): Promise<boolean> {
    return this.#change(() => this.#api.changeOrganization(this.orgId, { allowApiTokens: on }));
  }

  setHideFormBadge(on: boolean): Promise<boolean> {
    return this.#change(() => this.#api.changeOrganization(this.orgId, { hideFormBadge: on }));
  }

  /** Starts EDU self-service verification by emailing a one-time link to `email`. */
  requestEduVerification(email: string, language: string): Promise<void> {
    return this.#api.requestEduVerification(this.orgId, email, language);
  }

  /**
   * Streams the organization's audit log as NDJSON and returns it directly so callers
   * can save the download before running any follow-up reload.
   */
  exportAudit(): Promise<{ bytes: Blob; name: string }> {
    return this.#api.exportAudit(this.orgId);
  }

  /**
   * Reads the records again after an export, for `org_audit_exported` to appear. A read
   * that fails leaves the file saved and the records marked stale (`recordsStale`), for
   * the screen to say so and to read them again.
   */
  async reloadRecords(): Promise<void> {
    const seq = ++this.#recordsSeq;
    try {
      const records = await this.#api.records(this.orgId);
      if (seq === this.#recordsSeq) [this.records, this.recordsStale] = [records, false];
    } catch (error) {
      if (seq !== this.#recordsSeq) return;
      this.recordsStale = true;
      if (isSignedOut(error)) this.#shell?.report('load', error);
    }
  }

  /** Its plan, and what it used of it. */
  async usage(): Promise<OrgUsage> {
    const seq = ++this.#usageSeq;
    const data = await this.#api.usage(this.orgId);
    if (seq === this.#usageSeq) {
      this.canExportAuditLog = data.entitlements.canExportAuditLog;
    }
    return data;
  }

  /** Server-owned plan quote for the organization plan calculator. */
  quotePlan(request: PlanQuoteRequest): Promise<PlanQuote> {
    return this.#api.quotePlan(this.orgId, request);
  }

  /** The personal API tokens of its members that reach its workspaces. */
  apiTokens(): Promise<MemberApiToken[]> {
    return this.#api.apiTokens.list(this.orgId);
  }

  /**
   * Takes a member's token out of the organization at once: it reaches none of its
   * workspaces any more. What it reaches elsewhere is its owner's to end.
   */
  revokeApiToken(tokenId: string): Promise<void> {
    return this.#api.apiTokens.revoke(this.orgId, tokenId);
  }

  /** Its webhooks: endpoints posted its events, and their logs. */
  get webhooks(): OrgWebhooks {
    return this.#api.webhooks;
  }

  /** The organization's AI assistant: whether it is on, and whose key it uses. */
  aiSettings(): Promise<OrgAiSettings> {
    return this.#api.ai.settings(this.orgId);
  }

  /** Changes the assistant; the records are read again, which name what changed. */
  saveAiSettings(change: OrgAiChange): Promise<OrgAiSettings> {
    return this.#reading(() => this.#api.ai.save(this.orgId, change));
  }

  /** Tries settings with the provider, or without them the configuration requests would use now. */
  testAi(input?: OrgAiTestInput): Promise<OrgAiTest> {
    return this.#api.ai.test(this.orgId, input);
  }

  /** The embeddings of the organization's search: who makes them, and where its text goes now. */
  async embeddingsSettings(): Promise<OrgEmbeddingsSettings> {
    return (await this.#api.embeddings()).settings(this.orgId);
  }

  /** Changes the embeddings; the records are read again, which name what changed. */
  saveEmbeddings(change: OrgEmbeddingsChange): Promise<OrgEmbeddingsSettings> {
    return this.#reading(async () => (await this.#api.embeddings()).save(this.orgId, change));
  }

  /** Tries where the organization's text goes now. */
  async testEmbeddings(): Promise<OrgEmbeddingsTest> {
    return (await this.#api.embeddings()).test(this.orgId);
  }

  /** The organization's map service for trips: whether it is on, and whose key it uses. */
  geoSettings(): Promise<OrgGeoSettings> {
    return this.#api.geo.settings(this.orgId);
  }

  /** Turns the map service on or off, stores a new key or takes the stored one away. */
  saveGeoSettings(change: OrgGeoChange): Promise<OrgGeoSettings> {
    return this.#reading(() => this.#api.geo.save(this.orgId, change));
  }

  /** Turns the map service off and forgets the organization's key. */
  removeGeoSettings(): Promise<OrgGeoSettings> {
    return this.#reading(() => this.#api.geo.remove(this.orgId));
  }
}
