<!--
  The app: starts the backend, loads the reader's workspace, and puts the
  screens together. `WorkspaceShellHost` and `OrgHost` are loaded on demand, and
  `SignInHost` and `InviteHost` fetch their pages (`SignInPage`, `InvitePage`) on
  demand, so pre-authentication screens do not fetch the workspace shell.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const orgHostChunk = new LazyChunk(() => import('./OrgHost.svelte'));
  const operatorAdminChunk = new LazyChunk(() => import('./OperatorAdminHost.svelte'));
  const accountLeavingChunk = new LazyChunk(
    () => import('$lib/features/account/AccountLeaving.svelte'),
  );
  const workspaceShellChunk = new LazyChunk(() => import('./WorkspaceShellHost.svelte'));
</script>

<script lang="ts">
  import { onMount, untrack } from 'svelte';

  import { viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
  import { forgetInviteToken } from '$lib/fragment-token.ts';
  import {
    isBackendError,
    isSignedOut,
    type Account,
    type OperatorAdminApi,
  } from '$lib/state/backend.ts';
  import { isOpen } from '$lib/state/workspace-entry.ts';
  import { hasNewerReader, signedInHere } from '$lib/state/view-looks.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import type { Organizations } from '$lib/state/organization.ts';
  import { safeOidcAuthorizationUrl } from '$lib/state/oidc.ts';
  import * as Tooltip from '$lib/ui/tooltip/index.js';

  import { followAddress, restorableWorkspace } from './address.svelte.ts';
  import { Administered } from './administered.svelte.ts';
  import { startBackend } from './backend.ts';
  import { earlyChunksForRoute } from './early-chunks.ts';
  import {
    endFocus,
    forgetStudioDrafts,
    forgetTodayKept,
    forgetUnscoped,
  } from './last-workspace.ts';
  import InviteHost from './InviteHost.svelte';
  import LazyView from './LazyView.svelte';
  import { currentLocale, followAccountLanguage } from './locale.ts';
  import { boardPageChunk } from './page-chunks.ts';
  import Problems from './Problems.svelte';
  import { keepReturn, resume, returnToSite, takeReturn } from './return-to.ts';
  import { workspaceIdOf, type Router } from './router.svelte.ts';
  import type { SignInFlowContext } from './sign-in-flow.ts';
  import { signInWays } from './sign-in-organizations.ts';
  import SignInHost from './SignInHost.svelte';
  import { startWorkspace } from './start-workspace.ts';
  import StartScreen from './StartScreen.svelte';

  let { router }: { router: Router } = $props();

  let workspace = $state.raw<Workspace | undefined>(undefined);
  let account = $state.raw<Account | undefined>(undefined);
  let organizations = $state.raw<Organizations | undefined>(undefined);
  let loadOperatorAdmin = $state.raw<(() => Promise<OperatorAdminApi>) | undefined>(undefined);
  let onPoliciesUpdated = $state.raw<(() => void) | undefined>(undefined);
  let policyRevision = $state(0);
  /** The organization the reader administers, once asked; the sidebar then leads to it. */
  const administered = new Administered(
    () => workspace,
    () => organizations,
  );
  /**
   * The address of the account just made on this page: its first sign-in
   * copies the welcome board. Another account signed in here gets none.
   */
  let registered: { email: string } | undefined;

  /** What the address says of a sign-in through a provider that just came back. */
  const initialSearch = location.search;
  const cameBack = new URLSearchParams(initialSearch);
  /** A provider was connected to the account just now: the settings say so, until they close. */
  let justLinked = $state(cameBack.has('oidc_linked'));
  let settingsOpen = $state(cameBack.has('oidc_linked'));
  /** The settings were opened for the connected sign-ins: that part comes into view. */
  let linkedAsked = $state(cameBack.has('oidc_linked'));
  /**
   * A sign-in through a provider came back refused (`/login?oidc_error=…`)
   * while the reader is signed in: told in the page, until they go on.
   */
  let refusal = $state(cameBack.get('oidc_error'));
  const refused = $derived(router.route.kind === 'unknown' ? refusal : null);
  let leftSession = false;

  function openLinked(): void {
    linkedAsked = true;
    settingsOpen = true;
  }

  /** A session that is over is signing out, whatever was being asked: told, and passed on. */
  async function signedIn<T>(doing: () => Promise<T>): Promise<T> {
    try {
      return await doing();
    } catch (error) {
      if (isSignedOut(error)) workspace?.report('save', error);
      throw error;
    }
  }

  /** Sends the browser to the provider of an organization, to come back to this address. */
  async function toProvider(orgId: string, linkPassword?: string): Promise<void> {
    if (!account) return;
    // Started by this page's own request; the browser then goes to the provider.
    const address = safeOidcAuthorizationUrl(await account.startOidc(orgId, linkPassword));
    // Written from the route: of its query, what the app reads (`?ws=`), and nothing else.
    keepReturn(router.href(router.route));
    location.assign(address);
  }

  /** What the pages that sign in and that make an account read and start. */
  const ways = $derived(signInWays(account, (orgId: string) => toProvider(orgId), router.href({})));

  onMount(() => {
    resume(router, cameBack);
    void startBackend().then(async (started) => {
      ({ account, organizations, loadOperatorAdmin, onPoliciesUpdated } = started);
      const made = startWorkspace(started, router);
      workspace = made;
      const dev = (window as unknown as { fvociDev?: object }).fvociDev;
      if (dev) Object.assign(dev, { workspace: made });
      await made.load(workspaceIdOf(router.route), followsLanguage, () =>
        restorableWorkspace(router, made),
      );
    });
    return () => {
      workspace?.close();
    };
  });

  // A session that is over (401) forgets unscoped state and open files, as signing out does, but
  // not who has signed in in another tab since. The studio's drafts, the plans of the day and the
  // focus timer stay: they name their reader, and are there again once they sign in.
  $effect(() => {
    if (workspace?.status === 'signedOut') {
      forgetUnscoped({ keepViewReader: hasNewerReader() });
      viewing.forget();
    }
  });

  // Signed in to copy a published site, the reader goes back to it.
  $effect(() => {
    if (workspace?.status === 'ready') {
      untrack(() => {
        returnToSite(router);
      });
    }
  });

  // Signed in, lock the active view-look reader immediately at session acceptance (before lazy
  // `WorkspaceShellHost` mounts) and clear what any prior account left: drafts, plans, a timer.
  $effect(() => {
    const me = workspace?.me;
    if (me) {
      signedInHere(me);
      forgetStudioDrafts(me.id);
      forgetTodayKept(me.id);
    }
  });

  // Leaving a board screen for any non-board route parks the open board immediately (§1.4.1).
  $effect(() => {
    const kind = router.route.kind;
    if (kind !== 'board' && kind !== 'shared') workspace?.closeBoard();
  });

  /**
   * The page in the language of the account, once its settings are read:
   * another device may have chosen it. A page that loads again for it says
   * so, and the workspace reads nothing more on this one: what is under way
   * when a page goes is cut off, and Safari tells each such request as an error.
   */
  function followsLanguage(settings: { language: string }): boolean {
    return followAccountLanguage(settings.language);
  }

  /** Reads the workspace again after a failure, and follows its language as the first load does. */
  async function retryLoad(): Promise<void> {
    const current = workspace;
    await current?.load(workspaceIdOf(router.route), followsLanguage, () =>
      restorableWorkspace(router, current),
    );
  }

  /**
   * Signs out, and starts the page again at its root: nothing of the
   * account that was signed in stays in memory. When the server does not
   * end the session (no answer, a refusal), the page stays as it is and
   * says so; a session that was over already (401) counts as signed out.
   */
  function leaveAccount(): void {
    forgetUnscoped();
    forgetStudioDrafts();
    forgetTodayKept();
    viewing.forget();
    workspace?.close();
    takeReturn();
    forgetInviteToken();
    leftSession = true;
    document.getElementById('app')?.replaceChildren();
  }

  /** What the sign-in page's flow reads of the app, as it is when the reader signs in. */
  function signInFlow(accounts: Account): SignInFlowContext {
    return {
      account: accounts,
      workspace,
      router,
      registered,
      clearRegistered: () => {
        registered = undefined;
      },
      leaveAccount,
      followsLanguage,
    };
  }

  async function signOut(): Promise<void> {
    // First, while the session may still change the time log.
    if (workspace) await endFocus(workspace);
    try {
      await account?.signOut();
    } catch (error) {
      if (!isBackendError(error) || error.status !== 401) {
        workspace?.report('save', error);
        return;
      }
    }
    leaveAccount();
    router.restart({});
  }

  /** The token of the invitation (`/invite/<token>`), already captured & stripped by `Router` (H-8, S10). */
  const invitation = $derived(router.route.kind === 'invite' ? router.invitation : undefined);

  // Fetch the signed-in shell (and `BoardPage` on board routes) in parallel with workspace visit
  // loading once `me()` (or the in-memory backend) confirms a signed-in session; pre-auth and
  // ended-session screens (`signedOut`, `leaving`, `/invite/…`) never fetch shell or board chunks.
  $effect.pre(() => {
    const plan = earlyChunksForRoute({
      status: workspace?.status,
      hasMe: workspace?.me !== undefined,
      isAdmin: workspace?.me?.isAdmin === true,
      hasAccount: account !== undefined,
      hasInvitation: invitation !== undefined,
      routeKind: router.route.kind,
    });
    if (plan === 'none') return;
    untrack(() => {
      if (plan === 'org') {
        orgHostChunk.ensure();
        return;
      }
      if (plan === 'operator-admin') {
        operatorAdminChunk.ensure();
        return;
      }
      workspaceShellChunk.ensure();
      if (plan === 'shell-and-board') boardPageChunk.ensure();
    });
  });

  followAddress(
    () => router,
    () => workspace,
  );

  /** The reader's workspaces that this session opens: where else to go from one it does not. */
  const openWorkspaces = $derived(
    (workspace?.workspaces ?? [])
      .filter(isOpen)
      .map((one) => ({ ...one, href: router.href({ workspaceId: one.id }) })),
  );
</script>

<!-- Back by the browser's "back" from a provider the reader left for: nothing is on its way any more. -->
<svelte:window
  onpageshow={(event: PageTransitionEvent) => {
    if (event.persisted) {
      takeReturn();
      if (leftSession) location.reload();
    }
  }}
/>

<Tooltip.Provider>
  {#if !workspace || workspace.status === 'idle' || workspace.status === 'loading'}
    <StartScreen />
  {:else if workspace.status === 'leaving' && account}
    {@const waiting = account}
    <LazyView chunk={accountLeavingChunk} fullPage>
      {#snippet children(AccountLeaving)}
        <AccountLeaving
          read={() => waiting.deletion()}
          onCancel={async () => {
            await waiting.cancelDeletion();
            location.reload();
          }}
          onStale={() => void retryLoad()}
          onSignOut={() => void signOut()}
          locale={currentLocale()}
        />
      {/snippet}
    </LazyView>
    <Problems {workspace} />
  {:else if invitation !== undefined && account}
    <InviteHost
      {workspace}
      {account}
      {router}
      token={invitation}
      {ways}
      onSso={(orgId: string) => toProvider(orgId)}
    />
  {:else if workspace.status === 'signedOut' && account}
    {@const accounts = account}
    <SignInHost
      {account}
      {router}
      {ways}
      leavingDays={Number(cameBack.get('account_leaving')) || undefined}
      flow={() => signInFlow(accounts)}
      onRegistered={(email: string) => {
        registered = { email };
      }}
    />
  {:else if workspace.status !== 'ready'}
    <StartScreen onRetry={() => void retryLoad()} />
  {:else if router.route.kind === 'operatorAdmin' && workspace.me?.isAdmin === true && loadOperatorAdmin}
    {@const shownWorkspace = workspace}
    {@const loadApi = loadOperatorAdmin}
    {@const accounts = account}
    <LazyView chunk={operatorAdminChunk} fullPage>
      {#snippet children(OperatorAdminHost)}
        <OperatorAdminHost
          workspace={shownWorkspace}
          {loadApi}
          security={accounts && (() => accounts.security())}
          {router}
          onPoliciesUpdated={() => {
            onPoliciesUpdated?.();
            policyRevision += 1;
          }}
        />
      {/snippet}
    </LazyView>
    <Problems {workspace} />
  {:else if router.route.kind === 'org'}
    {@const orgId = router.route.orgId}
    {@const shownWorkspace = workspace}
    <LazyView chunk={orgHostChunk} fullPage>
      {#snippet children(OrgHost)}
        <OrgHost
          workspace={shownWorkspace}
          {account}
          {organizations}
          {orgId}
          {router}
          {openWorkspaces}
          onSso={toProvider}
          onOpenLinked={openLinked}
        />
      {/snippet}
    </LazyView>
    <Problems {workspace} />
  {:else}
    {@const shownWorkspace = workspace}
    <LazyView chunk={workspaceShellChunk} fullPage>
      {#snippet children(WorkspaceShellHost)}
        <WorkspaceShellHost
          workspace={shownWorkspace}
          {account}
          {organizations}
          {administered}
          {router}
          {initialSearch}
          {openWorkspaces}
          {refused}
          onClearRefusal={() => {
            refusal = null;
          }}
          {justLinked}
          {linkedAsked}
          onOpenLinked={openLinked}
          bind:settingsOpen={
            () => settingsOpen,
            (open: boolean) => {
              settingsOpen = open;
              // Said once, and asked for once: the next opening is the reader's own.
              if (!open) [justLinked, linkedAsked] = [false, false];
            }
          }
          {signedIn}
          onProvider={toProvider}
          onSignOut={() => void signOut()}
          onLeaveAccount={leaveAccount}
          {policyRevision}
        />
      {/snippet}
    </LazyView>
    {#if !workspaceShellChunk.value}
      <Problems {workspace} />
    {/if}
  {/if}
</Tooltip.Provider>
