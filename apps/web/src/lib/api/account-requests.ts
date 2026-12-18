/**
 * Account, authentication, invitation and workspace-list requests of the server
 * backend (`requests.ts`): pure HTTP calls that do not depend on a workspace path.
 */
import type { AccountPatch } from '../logic/person-names.ts';
import type { Registered } from '../state/account-types.ts';
import type {
  AcceptedInvitation,
  AccountDeletion,
  DavTrashScope,
  DeletedDavItem,
  EmptyTrashResult,
  FeedbackSubmissionRequest,
  FeedbackSubmitted,
  InvitationPreview,
  JoinWaitlistRequest,
  LinkedIdentity,
  LoginOptions,
  NewAccount,
  Paging,
  PersonalDataPackage,
  ReconsentRequest,
  Registration,
  SessionBootstrap,
  User,
  UserOrganization,
  WorkspaceInfo,
} from '../state/backend.ts';
import type { BoardCardTemplates } from '../state/board-card-template-types.ts';

import { safeOidcAuthorizationUrl } from '../state/oidc.ts';
import type { OrgDeletion } from '../state/security.ts';
import type { SyncedBlocks } from '../state/synced-block-types.ts';

import { settingsOf, userOf, workspacesOf, type Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { lazyClient } from './lazy-client.ts';
import { orgDeletionsWaiting } from './org-deletions.ts';

/**
 * The account as the server takes it: a handle or a display name that is empty is left
 * out, the handle for the server to make of the address.
 */
function accountOf(account: NewAccount): Schemas['NewAccount'] {
  const { acceptedTerms, acceptedPrivacy, confirmedAge } = account;
  return {
    ...(account.username?.trim() ? { username: account.username } : {}),
    email: account.email,
    password: account.password,
    ...(account.displayName ? { displayName: account.displayName } : {}),
    ...(acceptedTerms !== undefined ? { acceptedTerms } : {}),
    ...(acceptedPrivacy !== undefined ? { acceptedPrivacy } : {}),
    ...(confirmedAge !== undefined ? { confirmedAge } : {}),
  };
}

/** Converts a `Me` wire payload into the domain `User` with self-only compliance fields. */
function meOf(me: Schemas['Me']): User {
  const {
    email,
    pendingEmail,
    hasPassword,
    termsVersion,
    termsAcceptedAt,
    privacyVersion,
    privacyAcceptedAt,
    ageConfirmedAt,
    processingSuspendedAt,
  } = me;
  return {
    ...userOf(me),
    email,
    pendingEmail: pendingEmail ?? undefined,
    hasPassword,
    termsVersion: termsVersion ?? undefined,
    termsAcceptedAt: termsAcceptedAt ?? undefined,
    privacyVersion: privacyVersion ?? undefined,
    privacyAcceptedAt: privacyAcceptedAt ?? undefined,
    ageConfirmedAt: ageConfirmedAt ?? undefined,
    processingSuspendedAt: processingSuspendedAt ?? undefined,
  };
}

export class AccountRequests {
  readonly #http: Http;
  /**
   * Synced blocks, fetched as their own chunk on first use (`synced-blocks.ts`):
   * each request names its workspace, as these name no workspace path.
   */
  readonly syncedBlocks = lazyClient<SyncedBlocks>(() =>
    import('./synced-blocks.ts').then(
      ({ ServerSyncedBlocks }) => new ServerSyncedBlocks(this.#http),
    ),
  );
  /** The card templates of boards, fetched as their own chunk the first time (`board-card-templates.ts`). */
  readonly boardCardTemplates = lazyClient<BoardCardTemplates>(() =>
    import('./board-card-templates.ts').then(
      ({ ServerBoardCardTemplates }) => new ServerBoardCardTemplates(this.#http),
    ),
  );
  #userId: string | undefined;
  #userCacheGen = 0;
  #trashRetentionDays: number | undefined;
  #retentionCacheGen = 0;

  constructor(http: Http) {
    this.#http = http;
    // A request the server did not read is sent again as the account it was refused under.
    http.account = () => this.#userId;
  }

  /** Clears the cached signed-in user ID and boot retention on sign-in or sign-out (§1.3.5). */
  protected forgetCachedUser(): void {
    this.#userCacheGen += 1;
    this.#retentionCacheGen += 1;
    this.#userId = undefined;
    this.#trashRetentionDays = undefined;
  }

  /** Returns the cached default trash retention primed by `bootstrap()`, if any. */
  protected cachedTrashRetentionDays(): number | undefined {
    return this.#trashRetentionDays;
  }

  /** Clears the cached default trash retention when client config is invalidated. */
  protected forgetCachedTrashRetentionDays(): void {
    this.#retentionCacheGen += 1;
    this.#trashRetentionDays = undefined;
  }

  /** Returns the signed-in user's ID, reusing the last `me()` result when known (§1.3.5). */
  protected async currentUserId(): Promise<string> {
    if (this.#userId !== undefined) return this.#userId;
    return (await this.me()).id;
  }

  async register(registration: Registration, language = ''): Promise<Registered> {
    const request: Schemas['RegisterRequest'] = {
      ...accountOf(registration),
      // Left out for none: the account starts in its own space alone.
      ...(registration.organizationName ? { organizationName: registration.organizationName } : {}),
      // The language of the confirmation mail, where the server sends one.
      ...(language ? { language } : {}),
    };
    // 201 with the account, or 202 with nothing: the address is to be confirmed first.
    const made = await this.#http.request<Schemas['User'] | undefined>(
      '/api/v1/register',
      {},
      { method: 'POST', json: request },
    );
    return made === undefined ? 'waiting' : 'made';
  }

  /** The token goes in the body: an address would keep it in logs. */
  async previewInvitation(token: string): Promise<InvitationPreview> {
    const request: Schemas['InvitationToken'] = { token };
    const preview = await this.#http.request<Schemas['InvitationPreview']>(
      '/api/v1/invitations/preview',
      {},
      { method: 'POST', json: request },
    );
    return {
      workspaceName: preview.workspaceName,
      inviterName: preview.inviterName,
      ...(typeof preview.containerTitle === 'string'
        ? { containerTitle: preview.containerTitle }
        : {}),
      ...(preview.containerKind ? { containerKind: preview.containerKind } : {}),
      ssoRequired: preview.ssoRequired,
      ...(typeof preview.organizationId === 'string'
        ? { organizationId: preview.organizationId }
        : {}),
    };
  }

  async acceptInvitation(
    token: string,
    account?: NewAccount,
    language = '',
  ): Promise<AcceptedInvitation | 'waiting'> {
    const request: Schemas['AcceptInvitation'] = {
      token,
      ...(language ? { language } : {}),
      ...(account ? { account: accountOf(account) } : {}),
    };
    // 202 with nothing: the new account waits for its address to be confirmed.
    const accepted = await this.#http.request<Schemas['AcceptedInvitation'] | undefined>(
      '/api/v1/invitations/accept',
      {},
      { method: 'POST', json: request },
    );
    if (accepted === undefined) return 'waiting';
    return {
      workspaceId: accepted.workspaceId,
      ...(accepted.containerId ? { containerId: accepted.containerId } : {}),
      ...(accepted.containerKind ? { containerKind: accepted.containerKind } : {}),
    };
  }

  async loginOptions(orgId: string | undefined, signal?: AbortSignal): Promise<LoginOptions> {
    const options = await this.#http.request<Schemas['LoginOptions']>(
      '/api/v1/login-options',
      {},
      signal ? { query: { org: orgId }, signal } : { query: { org: orgId } },
    );
    return {
      ...(options.organization ? { organization: options.organization } : {}),
      registrationOpen: options.registrationOpen,
      mailEnabled: options.mailEnabled,
      emailVerification: options.emailVerification,
      organizationRequired: options.organizationRequired,
      signupValve: options.signupValve,
      passkeys: options.passkeys,
    };
  }

  /**
   * Starts a sign-in through the organization's provider, as a request of this
   * page (which another site's page cannot send): the address to send the
   * browser to. The cookie that ties the sign-in to this browser comes with it.
   * With `linkPassword` it connects the provider to the reader's account.
   */
  async startOidc(orgId: string, linkPassword?: string): Promise<string> {
    const body: Schemas['OidcStartRequest'] | undefined =
      linkPassword === undefined ? undefined : { linkPassword };
    const started = await this.#http.request<Schemas['OidcStart']>(
      '/api/v1/auth/oidc/start',
      {},
      { method: 'POST', query: { org: orgId }, json: body },
    );
    return safeOidcAuthorizationUrl(started.authorizationUrl);
  }

  async startOidcCarryOver(orgId: string): Promise<string> {
    const started = await this.#http.request<Schemas['OidcStart']>(
      '/api/v1/auth/oidc/held/carry-over',
      {},
      { method: 'POST', query: { org: orgId } },
    );
    return safeOidcAuthorizationUrl(started.authorizationUrl);
  }

  async finishHeldSignIn(orgId: string): Promise<void> {
    this.forgetCachedUser();
    await this.#http.request(
      '/api/v1/auth/oidc/held/sign-in',
      {},
      { method: 'POST', query: { org: orgId } },
    );
    this.forgetCachedUser();
  }

  async identities(): Promise<LinkedIdentity[]> {
    return this.#http.request<Schemas['LinkedIdentity'][]>('/api/v1/users/me/identities');
  }

  async deletion(): Promise<AccountDeletion> {
    return this.#http.request<Schemas['AccountDeletion']>('/api/v1/users/me/deletion');
  }

  async requestDeletion(username: string, password: string, immediate = false): Promise<number> {
    const request: Schemas['DeleteAccountRequest'] = {
      username,
      ...(password ? { password } : {}),
      ...(immediate ? { immediate: true } : {}),
    };
    const asked = await this.#http.request<Schemas['AccountDeletionAsked']>(
      '/api/v1/users/me/deletion',
      {},
      { method: 'POST', json: request },
    );
    this.forgetCachedUser();
    return asked.deleteAfter;
  }

  async cancelDeletion(): Promise<void> {
    await this.#http.request('/api/v1/users/me/deletion', {}, { method: 'DELETE' });
  }

  async leaveOrganization(orgId: string): Promise<void> {
    await this.#http.request('/api/v1/org/{orgId}/leave', { orgId }, { method: 'POST' });
  }

  async unlinkIdentity(identity: LinkedIdentity, password: string): Promise<void> {
    const request: Schemas['UnlinkRequest'] = {
      issuer: identity.issuer,
      subject: identity.subject,
      password,
    };
    await this.#http.request(
      '/api/v1/users/me/identities',
      {},
      { method: 'DELETE', json: request },
    );
  }

  /** The reader, with what only they are told of their account: its address, whether it has a password. */
  async me(): Promise<User> {
    const userGen = this.#userCacheGen;
    const me = await this.#http.request<Schemas['Me']>('/api/v1/users/me');
    if (userGen === this.#userCacheGen) this.#userId = me.id;
    return meOf(me);
  }

  /**
   * Reads the signed-in user, their workspaces, settings, and default trash
   * retention in one snapshot (`getBootstrap`), priming the cached user ID
   * and default retention period so follow-up calls avoid extra round-trips.
   */
  async bootstrap(): Promise<SessionBootstrap> {
    const userGen = this.#userCacheGen;
    const retentionGen = this.#retentionCacheGen;
    const boot = await this.#http.request<Schemas['UserBootstrap']>('/api/v1/users/me/bootstrap');
    if (userGen === this.#userCacheGen) this.#userId = boot.me.id;
    if (retentionGen === this.#retentionCacheGen) {
      this.#trashRetentionDays = boot.trashRetentionDays;
    }
    return {
      me: meOf(boot.me),
      workspaces: workspacesOf(boot.workspaces),
      settings: settingsOf(boot.settings),
      trashRetentionDays: boot.trashRetentionDays,
    };
  }

  /** Exports the caller's PIPA Article 35 personal data package. */
  personalData(): Promise<PersonalDataPackage> {
    return this.#http.request<Schemas['PersonalDataPackage']>('/api/v1/users/me/personal-data');
  }

  /**
   * Streams the caller's PIPA Article 35 portable ZIP archive, or its part of the
   * workspace `workspaceId` alone.
   */
  async exportPersonalArchive(workspaceId?: string): Promise<Blob> {
    const response = await this.#http.respond(
      '/api/v1/users/me/personal-data/export',
      {},
      { query: { workspaceId } },
    );
    return response.blob();
  }

  /** Records an email address on the PIPA-consented signup waitlist. */
  async joinWaitlist(request: JoinWaitlistRequest): Promise<void> {
    const json: Schemas['JoinWaitlistRequest'] = {
      email: request.email,
      note: request.note ?? '',
      language: request.language ?? '',
      acceptedPrivacy: request.acceptedPrivacy,
    };
    await this.#http.request('/api/v1/waitlist', {}, { method: 'POST', json });
  }

  /** Records explicit re-consent to active policies and returns the updated `Me`. */
  async reconsent(request: ReconsentRequest): Promise<User> {
    const userGen = this.#userCacheGen;
    const json: Schemas['ReconsentRequest'] = {
      acceptedTerms: request.acceptedTerms,
      acceptedPrivacy: request.acceptedPrivacy,
      confirmedAge: request.confirmedAge,
    };
    const me = await this.#http.request<Schemas['Me']>(
      '/api/v1/users/me/consent',
      {},
      { method: 'POST', json },
    );
    if (userGen === this.#userCacheGen) this.#userId = me.id;
    return meOf(me);
  }

  /**
   * Gives an account without a password its first one; the session goes on
   * under a new cookie. A session not made through the provider in the last
   * five minutes is 403 (`sign_in_again`), an account with one 409.
   */
  async setPassword(password: string): Promise<void> {
    const request: Schemas['SetPasswordRequest'] = { password };
    await this.#http.request(
      '/api/v1/users/me/password',
      {},
      { method: 'PUT', json: request, rotates: true },
    );
  }

  /** The session goes on under a new cookie, which the browser keeps by itself. */
  async changePassword(oldPassword: string, newPassword: string): Promise<void> {
    const request: Schemas['ChangePasswordRequest'] = { oldPassword, newPassword };
    await this.#http.request(
      '/api/v1/users/me/password',
      {},
      { method: 'POST', json: request, rotates: true },
    );
  }

  /**
   * The session goes on under a new cookie, and its connections stay: the
   * server asks them as the session is from then on, so what the own space
   * had refused is asked again on the connection the page has.
   */
  async confirmPassword(password: string): Promise<void> {
    const request: Schemas['ConfirmPasswordRequest'] = { password };
    const path = '/api/v1/users/me/password/confirm';
    await this.#http.request(path, {}, { method: 'POST', json: request, rotates: true });
  }

  async patchMe(patch: AccountPatch): Promise<User> {
    const change: Schemas['AccountChange'] = patch;
    return userOf(
      await this.#http.request<Schemas['User']>(
        '/api/v1/users/me',
        {},
        { method: 'PATCH', json: change },
      ),
    );
  }

  async workspaces(): Promise<WorkspaceInfo[]> {
    return workspacesOf(
      await this.#http.request<Schemas['UserWorkspace'][]>('/api/v1/users/me/workspaces'),
    );
  }

  orgDeletionsWaiting(): Promise<OrgDeletion[]> {
    return orgDeletionsWaiting(this.#http);
  }

  async organizations(): Promise<UserOrganization[]> {
    return this.#http.request<Schemas['UserOrganization'][]>('/api/v1/users/me/organizations');
  }

  async purgeDeletedContainer(workspaceId: string, containerId: string): Promise<void> {
    await this.#http.request(
      '/api/v1/w/{workspaceId}/trash/containers/{containerId}',
      { workspaceId, containerId },
      { method: 'DELETE' },
    );
  }

  emptyWorkspaceTrash(workspaceId: string): Promise<EmptyTrashResult> {
    return this.#http.request<Schemas['EmptyTrashResult']>(
      '/api/v1/w/{workspaceId}/trash',
      { workspaceId },
      { method: 'DELETE' },
    );
  }

  deletedDavNodes(
    workspaceId: string,
    scope: DavTrashScope,
    paging?: Paging,
  ): Promise<DeletedDavItem[]> {
    return this.#http.request<Schemas['DeletedDavItem'][]>(
      '/api/v1/w/{workspaceId}/trash/files',
      { workspaceId },
      { query: { scope, ...paging } },
    );
  }

  async restoreDeletedDavNode(
    workspaceId: string,
    nodeId: string,
    scope: DavTrashScope,
  ): Promise<void> {
    await this.#http.request(
      '/api/v1/w/{workspaceId}/trash/files/{nodeId}/restore',
      { workspaceId, nodeId },
      { method: 'POST', query: { scope } },
    );
  }

  async purgeDeletedDavNode(
    workspaceId: string,
    nodeId: string,
    scope: DavTrashScope,
  ): Promise<void> {
    await this.#http.request(
      '/api/v1/w/{workspaceId}/trash/files/{nodeId}',
      { workspaceId, nodeId },
      { method: 'DELETE', query: { scope } },
    );
  }

  submitFeedback(request: FeedbackSubmissionRequest): Promise<FeedbackSubmitted> {
    const json: Schemas['FeedbackSubmissionRequest'] = {
      category: request.category,
      summary: request.summary,
      message: request.message,
      contactEmail: request.contactEmail ?? '',
    };
    return this.#http.request<Schemas['FeedbackSubmitted']>(
      '/api/v1/feedback',
      {},
      { method: 'POST', json },
    );
  }
}
