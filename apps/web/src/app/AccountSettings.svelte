<!--
  The part of the settings that is the reader's account, where the features
  of the account meet: its address, the sign-ins connected to it, the
  personal API tokens it gives agents, leaving an organization, and deleting
  it; under them, the pages of the server's terms, where it names them. A
  session that is over is told as everywhere (`signedIn`).

  Left, an organization's workspaces are not among the reader's any more: the
  page goes from one of them to the workspace it would start in
  (`Workspace.firstChoice`), and the app forgets it administered it
  (`onLeft`).
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const zoteroPluginChunk = new LazyChunk(
    () => import('$lib/features/zotero-plugin/ZoteroPluginSection.svelte'),
  );
</script>

<script lang="ts">
  import { onMount } from 'svelte';

  import { nameOfWorkspace } from '$lib/components/workspace-name.ts';
  import AccountDeletion from '$lib/features/account/AccountDeletion.svelte';
  import CalendarFeedSection from '$lib/features/account/CalendarFeedSection.svelte';
  import LegalLinks from '$lib/features/account/LegalLinks.svelte';
  import ApiTokensSection from '$lib/features/account/ApiTokensSection.svelte';
  import { tokenWorkspaces } from '$lib/features/account/api-tokens.ts';
  import DavTokensSection from '$lib/features/account/DavTokensSection.svelte';
  import LinkedSignIns from '$lib/features/account/LinkedSignIns.svelte';
  import OrganizationLeaving from '$lib/features/account/OrganizationLeaving.svelte';
  import PasskeysSection from '$lib/features/account/PasskeysSection.svelte';
  import { leavableOrganizations } from '$lib/features/account/organization-leaving.ts';
  import PersonalPrivacySection from '$lib/features/account/PersonalPrivacySection.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { confirmPassword } from '$lib/state/account.ts';
  import type { NewApiToken } from '$lib/state/api-tokens.ts';
  import type { NewDavToken } from '$lib/state/dav-tokens.ts';
  import {
    isBackendError,
    isOwnSpace,
    type Account,
    type LinkedIdentity,
    type PersonalPrivacy,
    type SignInChoices,
    type UserOrganization,
  } from '$lib/state/backend.ts';
  import { leaveOrganization } from '$lib/state/workspace-entry.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import EmailChangeHost from './EmailChangeHost.svelte';
  import LazyView from './LazyView.svelte';
  import type { Router } from './router.svelte.ts';
  import { signInChoices, signInOrganizations } from './sign-in-organizations.ts';

  interface Props {
    workspace: Workspace;
    account: Account | undefined;
    privacy: PersonalPrivacy | undefined;
    router: Router;
    /** Does it; a session that is over is told, and passed on. */
    signedIn: <T>(doing: () => Promise<T>) => Promise<T>;
    /** Connects a sign-in through the organization's provider, which the browser goes to. */
    onLink: (orgId: string, password: string) => Promise<void>;
    /** Signs in through the organization's provider again, which the browser goes to. */
    onProvider?: ((orgId: string) => Promise<void>) | undefined;
    onUnlink: (identity: LinkedIdentity, password: string) => Promise<void>;
    /** A sign-in was connected just now. */
    justLinked: boolean;
    /** The email change part was asked for by name (e.g. from the email notice shortcut). */
    emailAsked?: boolean;
    /** The connected sign-ins were asked for by name. */
    linkedAsked: boolean;
    /** The privacy part was asked for by name (the yearly privacy notice's link). */
    privacyAsked?: boolean;
    /** The security part (the passkeys) was asked for by name (`/?settings=security`). */
    securityAsked?: boolean;
    /** Asks for the account to be deleted. */
    onDelete: (username: string, password: string, immediate?: boolean) => Promise<void>;
    /** The reader left the organization. */
    onLeft: (orgId: string) => void;
    /** Bumped after an account action that revokes every WebDAV device token. */
    davTokensRefreshKey?: number | undefined;
  }

  let {
    workspace,
    account,
    privacy,
    router,
    signedIn,
    onLink,
    onProvider,
    onUnlink,
    justLinked,
    emailAsked = false,
    linkedAsked,
    privacyAsked = false,
    securityAsked = false,
    onDelete,
    onLeft,
    davTokensRefreshKey,
  }: Props = $props();

  let organizations = $state.raw<UserOrganization[]>([]);
  let unread = $state(false);
  let loadToken = 0;

  async function loadOrganizations(): Promise<void> {
    if (!account) return;
    const token = ++loadToken;
    unread = false;
    try {
      const listed = await signedIn(() => workspace.backend.organizations());
      if (token === loadToken) {
        organizations = listed;
        unread = false;
      }
    } catch {
      if (token === loadToken) unread = true;
    }
  }

  onMount(() => {
    if (account && workspace.me?.processingSuspendedAt === undefined) void loadOrganizations();
    return () => {
      loadToken += 1;
    };
  });

  const leavable = $derived(leavableOrganizations(organizations));
  /** The spaces this session opens, whose part of the archive can be downloaded alone. */
  const archiveSpaces = $derived(
    workspace.workspaces
      .filter((shown) => !shown.ssoRequired && !shown.passwordRequired)
      .map((shown) => ({ id: shown.id, name: nameOfWorkspace(shown, m.shell_workspace_unnamed) })),
  );

  /** Forgets the organization left, and goes from its workspace if that was `shown`. */
  function forget(orgId: string, shown: boolean): void {
    organizations = organizations.filter((organization) => organization.id !== orgId);
    onLeft(orgId);
    if (shown) router.go({ workspaceId: workspace.firstChoice() });
    void loadOrganizations();
  }

  async function leave(orgId: string): Promise<void> {
    if (!account) return;
    const activeAccount = account;
    // Asked before: the workspace shown may hear of the leaving first.
    const shown = workspace.info?.orgId === orgId;
    try {
      await signedIn(() =>
        leaveOrganization(
          workspace,
          (left: string) => activeAccount.leaveOrganization(left),
          orgId,
        ),
      );
    } catch (error) {
      // Out of it already, left in another tab: as if left now.
      if (isBackendError(error) && error.status === 404) forget(orgId, shown);
      throw error;
    }
    forget(orgId, shown);
  }

  /**
   * The reader's organizations that sign in through a provider, for the archive's
   * sign-in again: the account may be connected to one of them only, so each is
   * offered and the reader chooses; those that could not be read are counted, for
   * the section to say so and read them again.
   */
  function providerOrganizations(signal?: AbortSignal): Promise<SignInChoices> {
    const current = account;
    if (!current) return Promise.resolve({ organizations: [], unread: 0 });
    return signInChoices(
      workspace.workspaces,
      (orgId: string, lookupSignal?: AbortSignal) => current.loginOptions(orgId, lookupSignal),
      signal ? { signal } : undefined,
    );
  }
  /** Scrolls to an account section and moves focus to its heading without mutating the URL hash. */
  function jumpTo(id: string): void {
    const section = document.getElementById(id);
    if (!section) return;
    section.scrollIntoView({ block: 'start' });
    const target = section.querySelector<HTMLElement>('h2, h3, h4') ?? section;
    if (!target.hasAttribute('tabindex')) target.setAttribute('tabindex', '-1');
    target.focus({ preventScroll: true });
  }
</script>

{#if account && workspace.me?.processingSuspendedAt === undefined}
  {@const currentAccount = account}
  <nav
    class="account-ia-nav"
    aria-label={m.shell_settings_group_account()}
    data-testid="account-settings-nav"
  >
    <button
      type="button"
      class="account-ia-link min-h-8 roomy:min-h-touch"
      onclick={() => {
        jumpTo('account-sec-email');
      }}
    >
      {m.email_change_title()}
    </button>
    <button
      type="button"
      class="account-ia-link min-h-8 roomy:min-h-touch"
      onclick={() => {
        jumpTo('account-sec-linked');
      }}
    >
      {m.account_linked_title()}
    </button>
    <button
      type="button"
      class="account-ia-link min-h-8 roomy:min-h-touch"
      onclick={() => {
        jumpTo('account-sec-passkeys');
      }}
    >
      {m.passkeys_title()}
    </button>
    <button
      type="button"
      class="account-ia-link min-h-8 roomy:min-h-touch"
      onclick={() => {
        jumpTo('account-sec-tokens');
      }}
    >
      {m.account_api_tokens_title()}
    </button>
    <button
      type="button"
      class="account-ia-link min-h-8 roomy:min-h-touch"
      onclick={() => {
        jumpTo('account-sec-feeds');
      }}
    >
      {m.account_calendar_feed_title()}
    </button>
    {#if workspace.me && privacy}
      <button
        type="button"
        class="account-ia-link min-h-8 roomy:min-h-touch"
        onclick={() => {
          jumpTo('account-sec-privacy');
        }}
      >
        {m.account_privacy_title()}
      </button>
    {/if}
    {#if workspace.me}
      <button
        type="button"
        class="account-ia-link min-h-8 roomy:min-h-touch"
        data-danger="true"
        onclick={() => {
          jumpTo('account-sec-danger');
        }}
      >
        {m.account_delete_title()}
      </button>
    {/if}
  </nav>
  <div id="account-sec-email" class="account-ia-group">
    <EmailChangeHost {workspace} account={currentAccount} reveal={emailAsked} />
  </div>
  <div id="account-sec-linked" class="account-ia-group">
    <LinkedSignIns
      read={() => signedIn(() => currentAccount.identities())}
      organizations={() =>
        signInOrganizations(workspace.workspaces, (orgId: string, lookupSignal?: AbortSignal) =>
          currentAccount.loginOptions(orgId, lookupSignal),
        )}
      {onLink}
      {onUnlink}
      {justLinked}
      reveal={linkedAsked}
    />
  </div>
  <div id="account-sec-passkeys" class="account-ia-group">
    <PasskeysSection
      security={() => currentAccount.security()}
      {signedIn}
      confirmPassword={(password: string) => signedIn(() => confirmPassword(workspace, password))}
      reveal={securityAsked}
    />
  </div>
  <div id="account-sec-tokens" class="account-ia-group">
    <ApiTokensSection
      read={() => signedIn(() => currentAccount.apiTokens.list())}
      issue={(token: NewApiToken) => signedIn(() => currentAccount.apiTokens.issue(token))}
      revoke={(tokenId: string) => signedIn(() => currentAccount.apiTokens.revoke(tokenId))}
      workspaces={tokenWorkspaces(workspace.workspaces)}
      currentWorkspaceId={isOwnSpace(workspace.info) ? undefined : workspace.info?.id}
      hasOwnSpace={workspace.workspaces.some(isOwnSpace)}
      hasPassword={workspace.me?.hasPassword !== false}
      origin={location.origin}
    />
    <DavTokensSection
      read={() => signedIn(() => currentAccount.davTokens().then((api) => api.list()))}
      issue={(token: NewDavToken) =>
        signedIn(() => currentAccount.davTokens().then((api) => api.issue(token)))}
      revoke={(tokenId: string) =>
        signedIn(() => currentAccount.davTokens().then((api) => api.revoke(tokenId)))}
      workspaces={tokenWorkspaces(workspace.workspaces)}
      hasOwnSpace={workspace.workspaces.some(isOwnSpace)}
      origin={location.origin}
      refreshKey={davTokensRefreshKey}
    />
    <LazyView chunk={zoteroPluginChunk}>
      {#snippet children(ZoteroPluginSection)}
        <ZoteroPluginSection origin={location.origin} basePath={router.basePath} />
      {/snippet}
    </LazyView>
  </div>
  <div id="account-sec-feeds" class="account-ia-group">
    <CalendarFeedSection
      read={() => signedIn(() => currentAccount.calendarFeed.status())}
      issue={() => signedIn(() => currentAccount.calendarFeed.issue())}
      revoke={() => signedIn(() => currentAccount.calendarFeed.revoke())}
    />
  </div>
{/if}
{#if workspace.me && privacy}
  {@const currentPrivacy = privacy}
  <div id="account-sec-privacy" class="account-ia-group">
    <PersonalPrivacySection
      me={workspace.me}
      locale={workspace.locale}
      timeZone={workspace.regional.timeZone}
      exportPersonalArchive={currentPrivacy.exportPersonalArchive
        ? (workspaceId?: string) =>
            signedIn(
              () =>
                currentPrivacy.exportPersonalArchive?.(workspaceId) ??
                Promise.reject(new Error('Personal archive export unavailable')),
            )
        : undefined}
      {archiveSpaces}
      confirmPassword={(pw: string) => signedIn(() => confirmPassword(workspace, pw))}
      signInOrganizations={workspace.me.hasPassword === false && onProvider
        ? providerOrganizations
        : undefined}
      onSignInAgain={onProvider}
      readCollectionNotice={() =>
        signedIn(() => currentPrivacy.personalData()).then((pkg) => pkg.collectionNotice)}
      reveal={privacyAsked}
    />
  </div>
{/if}
{#if workspace.me && account}
  {@const currentAccount = account}
  {#if workspace.me.processingSuspendedAt === undefined}
    <OrganizationLeaving
      organizations={leavable}
      hasPassword={workspace.me.hasPassword !== false}
      {unread}
      onRetry={() => void loadOrganizations()}
      onLeave={leave}
    />
  {/if}
  <div id="account-sec-danger" class="account-ia-group account-ia-danger">
    <AccountDeletion
      username={workspace.me.username}
      read={() => signedIn(() => currentAccount.deletion())}
      {onDelete}
    />
  </div>
{/if}
<!-- Pages that cannot be read are not linked: nothing here depends on them. -->
{#if account}
  {#await account.legalLinks().catch(() => ({})) then links}
    <LegalLinks {links} align="start" class="border-t pt-4" />
  {/await}
{:else if privacy}
  {#await privacy.legalPolicy().catch(() => ({})) then links}
    <LegalLinks {links} align="start" class="border-t pt-4" />
  {/await}
{/if}

<style>
  .account-ia-nav {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
    padding-top: 0.5rem;
    border-top: 1px solid var(--border);
  }

  .account-ia-link {
    display: inline-flex;
    align-items: center;
    padding: 0.125rem 0.625rem;
    border: 1px solid var(--border);
    border-radius: 9999px;
    background: transparent;
    color: var(--muted-foreground);
    font-size: 0.75rem;
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color 150ms ease,
      color 150ms ease;
  }

  .account-ia-link:hover {
    background: var(--accent);
    color: var(--foreground);
  }

  .account-ia-link[data-danger='true'] {
    color: var(--destructive);
  }

  .account-ia-group {
    display: grid;
    gap: 1rem;
    scroll-margin-top: 1rem;
  }

  .account-ia-danger {
    margin-top: 0.5rem;
  }

  @media (max-width: 40rem) {
    .account-ia-link {
      min-height: 2.75rem;
    }
  }
</style>
