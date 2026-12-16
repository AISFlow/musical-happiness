<!--
  The signed-in workspace shell (`AppShell`, `TopBarTools`, `WorkspacePane`,
  `PasswordNoticeHost`, `NextCardToast`, `FileViewerHost`, and lazy `AccountSettings`),
  split from `App.svelte` so pre-authentication screens do not download the shell.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const accountSettingsChunk = new LazyChunk(() => import('./AccountSettings.svelte'));
  const passwordNoticeChunk = new LazyChunk(() => import('./PasswordNoticeHost.svelte'));
  const boardFormsChunk = new LazyChunk(
    () => import('$lib/features/forms/BoardFormsSection.svelte'),
  );
  const orgDeletionBannerChunk = new LazyChunk(
    () => import('$lib/features/organization/OrgDeletionBanner.svelte'),
  );
  const secretNavChunk = new LazyChunk(() =>
    import.meta.env.STORYBOOK
      ? Promise.reject(new Error('unavailable'))
      : import('./AccountingNavButton.svelte'),
  );

  /** The address of the page asked for a part of the settings, and they were opened: once a page. */
  let settingsPartTaken = false;
</script>

<script lang="ts">
  import { onMount, type Snippet } from 'svelte';

  import FileViewerHost from '$lib/components/file-viewer/FileViewerHost.svelte';
  import { viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
  import type { FilePlace } from '$lib/file-viewer/session.svelte.ts';
  import { daysLeft } from '$lib/features/account/account-deletion.ts';
  import {
    settingsPartAsked,
    withoutSettingsPartAsked,
    type SettingsPart,
  } from '$lib/features/account/collection-sources.ts';
  import ReconsentBanner from '$lib/features/account/ReconsentBanner.svelte';
  import NextCardToast from '$lib/features/card/NextCardToast.svelte';
  import AppShell, { type PaneTools } from '$lib/features/shell/AppShell.svelte';
  import {
    provideBoardShareSection,
    type BoardShareSection,
  } from '$lib/features/shell/board-share-section.ts';
  import { provideMigrationOpener } from '$lib/features/shell/migration-opener.ts';
  import { paneCovered } from '$lib/layout/over-pane.svelte.ts';
  import { reconsentStatusOf, type LegalPolicy } from '$lib/logic/legal-links.ts';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import { confirmPassword, passwordChanged, recordReconsent } from '$lib/state/account.ts';
  import type { OrgDeletion } from '$lib/state/security.ts';
  import {
    isOwnSpace,
    type Account,
    type LinkedIdentity,
    type PersonalPrivacy,
    type WorkspaceInfo,
  } from '$lib/state/backend.ts';
  import { isGuest } from '$lib/state/people.ts';
  import { readerIn } from '$lib/state/reader-types.ts';
  import { startOrganization } from '$lib/state/workspace-entry.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import type { Organizations } from '$lib/state/organization.ts';
  import { signedInHere } from '$lib/state/view-looks.ts';

  import type { Administered } from './administered.svelte.ts';
  import BookingShareSection from './BookingShareSection.svelte';
  import { forgetUser } from './last-workspace.ts';
  import LazyView from './LazyView.svelte';
  import { browserLocale, followAccountLanguage, locales, shownLanguage } from './locale.ts';
  import { favoritePlaces } from './places.ts';
  import { warmPage } from './preload.ts';
  import Problems from './Problems.svelte';
  import { placeRoute, shownContainerId, type Router } from './router.svelte.ts';
  import TopBarTools from './TopBarTools.svelte';
  import WorkspacePane from './WorkspacePane.svelte';

  interface Props {
    workspace: Workspace;
    account: Account | undefined;
    organizations: Organizations | undefined;
    administered: Administered;
    router: Router;
    initialSearch: string;
    openWorkspaces: readonly (WorkspaceInfo & { href: string })[];
    refused: string | null;
    onClearRefusal: () => void;
    justLinked: boolean;
    linkedAsked: boolean;
    onOpenLinked: () => void;
    settingsOpen: boolean;
    signedIn: <T>(doing: () => Promise<T>) => Promise<T>;
    onProvider: (orgId: string, linkPassword?: string) => Promise<void>;
    onSignOut: () => void;
    onLeaveAccount: () => void;
    policyRevision?: number;
  }

  let {
    workspace,
    account,
    organizations,
    administered,
    router,
    initialSearch,
    openWorkspaces,
    refused,
    onClearRefusal,
    justLinked,
    linkedAsked,
    onOpenLinked,
    settingsOpen = $bindable(),
    signedIn,
    onProvider,
    onSignOut,
    onLeaveAccount,
    policyRevision = 0,
  }: Props = $props();

  const privacy = $derived(account ?? workspace.backend.privacy);
  // A board's share dialog draws its intake forms and booking pages, fetched the first time one opens.
  provideBoardShareSection(boardForms);
  provideMigrationOpener({
    href: () => {
      const workspaceId = workspace.info?.id;
      return workspaceId && workspace.backend.migrations && !isGuest(workspace)
        ? router.href({ kind: 'migrate', workspaceId })
        : undefined;
    },
    open: () => {
      const workspaceId = workspace.info?.id;
      if (!workspaceId || !workspace.backend.migrations || isGuest(workspace)) return;
      closeSettings(false);
      router.go({ kind: 'migrate', workspaceId });
    },
  });
  const formUrl = (token: string): string =>
    new URL(router.href({ formToken: token }), location.href).href;
  const isOperatorAdmin = $derived(workspace.me?.isAdmin === true);
  let legalPolicy = $state.raw<LegalPolicy | undefined>(undefined);
  let policyGen = 0;

  async function refreshLegalPolicy(
    source: PersonalPrivacy | undefined,
    meId: string | undefined,
  ): Promise<void> {
    const gen = ++policyGen;
    if (!source || !meId) {
      legalPolicy = undefined;
      return;
    }
    try {
      const loaded = await source.legalPolicy();
      if (gen === policyGen) legalPolicy = loaded;
    } catch {
      if (gen === policyGen) legalPolicy = undefined;
    }
  }

  $effect(() => {
    signedInHere(workspace.me); // who the server says is signed in, for the ways of looking kept
    const source = privacy;
    const meId = workspace.me?.id;
    if (policyRevision < 0) return;
    void refreshLegalPolicy(source, meId);
    return () => {
      policyGen += 1;
    };
  });

  const reconsentStatus = $derived(reconsentStatusOf(legalPolicy, workspace.me));
  $effect.pre(() => {
    if (settingsOpen && privacy) accountSettingsChunk.ensure();
  });
  /** The organizations the reader administers that wait to be deleted, read as the shell starts. */
  let deletionsWaiting = $state.raw<readonly OrgDeletion[]>([]);
  /** The part the settings were opened at by name (the yearly privacy notice's link, say). */
  let partAsked = $state<SettingsPart | undefined>(undefined);
  onMount(() => {
    const asked = settingsPartAsked(initialSearch);
    if (!settingsPartTaken && asked !== undefined) {
      settingsPartTaken = true;
      partAsked = asked;
      settingsOpen = true;
      // Told once: a reload does not open them again.
      const address = withoutSettingsPartAsked(location.href);
      if (address !== undefined) history.replaceState(history.state, '', address);
    }
    if (!account || workspace.me?.processingSuspendedAt !== undefined) return;
    let alive = true;
    const currentAccount = account;
    signedIn(() => currentAccount.orgDeletionsWaiting()).then(
      (waiting) => {
        if (alive) deletionsWaiting = waiting;
      },
      () => {
        if (alive) deletionsWaiting = [];
      },
    );
    return () => {
      alive = false;
    };
  });

  // Drops any open or in-flight file viewer/editor when the workspace locks or leaves its container.
  const activeContainerId = $derived(shownContainerId(router.route));
  const viewingScope = $derived(
    !workspace.me?.processingSuspendedAt &&
      workspace.entered === 'ready' &&
      workspace.info &&
      activeContainerId
      ? `${workspace.info.id}/${activeContainerId}`
      : undefined,
  );
  viewing.followScope(() => viewingScope);

  const unlink = (identity: LinkedIdentity, password: string): Promise<void> =>
    signedIn(() => account?.unlinkIdentity(identity, password) ?? Promise.resolve());

  /**
   * Saves the language to the account and shows the page in it. A refusal
   * leaves the page as it is, and says so (`changeSettings`).
   */
  async function chooseLanguage(setting: string): Promise<void> {
    await workspace.changeSettings({ language: setting });
    if (workspace.settings.language === setting) followAccountLanguage(setting);
  }

  async function askDeletion(username: string, password: string, immediate = false): Promise<void> {
    const due = await signedIn(async () => account?.requestDeletion(username, password, immediate));
    if (workspace.me) forgetUser(workspace.me.id);
    onLeaveAccount();
    if (immediate) router.restart({});
    else router.restart({}, { query: `account_leaving=${daysLeft(due ?? 0, Date.now())}` });
  }

  /** Starts an organization from the switcher, and goes to its workspace. */
  async function createOrganization(name: string): Promise<void> {
    if (!organizations) return;
    const api = organizations;
    const made = await signedIn(() =>
      startOrganization(workspace, (named) => api.createOrganization(named), name),
    );
    administered.started(made.orgId);
    router.go({ workspaceId: made.id });
  }

  const openRoute = (to: Parameters<Router['go']>[0]) => (): void => {
    router.go(to);
  };
  const pageNav = (
    kind: 'graph' | 'routines' | 'library' | 'goals' | 'catalog' | 'reader',
    enabled: unknown,
  ) =>
    enabled
      ? {
          active: router.route.kind === kind,
          onOpen: (): void => {
            if (workspace.info?.id) router.go({ kind, workspaceId: workspace.info.id });
          },
        }
      : undefined;
  async function agreeToPolicies(): Promise<void> {
    if (!privacy || !legalPolicy) return;
    const activePrivacy = privacy;
    await recordReconsent(
      workspace,
      (request) => signedIn(() => activePrivacy.reconsent(request)),
      {
        acceptedTerms: Boolean(legalPolicy.terms || legalPolicy.termsVersion !== ''),
        acceptedPrivacy: Boolean(legalPolicy.privacy || legalPolicy.privacyVersion !== ''),
        confirmedAge: true,
      },
    );
  }
  function closeSettings(open: boolean): void {
    const wasOpen = settingsOpen;
    settingsOpen = open;
    if (!open) {
      partAsked = undefined;
      emailAsked = false;
      if (wasOpen) davNoticeRefreshKey += 1;
    }
  }
  let emailAsked = $state(false);
  let shortcutsOpen = $state(false);
  let davTokensRefreshKey = $state(0);
  let davNoticeRefreshKey = $state(0);
  const openEmailSettings = (): void => {
    emailAsked = true;
    settingsOpen = true;
  };
</script>

{#snippet accountSettings()}
  {#if privacy}
    <LazyView chunk={accountSettingsChunk}>
      {#snippet children(AccountSettings)}
        <AccountSettings
          {workspace}
          {account}
          {privacy}
          {router}
          {signedIn}
          onLink={(orgId: string, password: string) => signedIn(() => onProvider(orgId, password))}
          onProvider={(orgId: string) => onProvider(orgId)}
          onUnlink={unlink}
          {justLinked}
          {emailAsked}
          {linkedAsked}
          privacyAsked={partAsked === 'privacy'}
          securityAsked={partAsked === 'security'}
          onDelete={askDeletion}
          onLeft={(orgId: string) => {
            administered.left(orgId);
          }}
          {davTokensRefreshKey}
        />
      {/snippet}
    </LazyView>
  {/if}
{/snippet}

{#snippet boardForms({ workspace: shown, board, forms, bookings }: BoardShareSection)}
  {#if forms && shown.backend.boardForms}
    <LazyView chunk={boardFormsChunk} quiet>
      {#snippet children(BoardFormsSection)}
        <BoardFormsSection workspace={shown} {board} {formUrl} />
      {/snippet}
    </LazyView>
  {/if}
  {#if bookings && shown.backend.bookings}
    <BookingShareSection workspace={shown} {board} {router} />
  {/if}
{/snippet}

{#snippet banners()}
  {#if account && deletionsWaiting.length > 0}
    {@const accounts = account}
    <LazyView chunk={orgDeletionBannerChunk} quiet>
      {#snippet children(OrgDeletionBanner)}
        <OrgDeletionBanner
          waiting={deletionsWaiting}
          locale={workspace.locale}
          security={() => accounts.security()}
          {signedIn}
          confirmPassword={(password: string) =>
            signedIn(() => confirmPassword(workspace, password))}
          onCancelled={() => {
            location.reload();
          }}
          {onProvider}
          inert={paneCovered()}
        />
      {/snippet}
    </LazyView>
  {/if}
  {#if legalPolicy && privacy && reconsentStatus.required}
    <ReconsentBanner
      policy={legalPolicy}
      status={reconsentStatus}
      onAgree={agreeToPolicies}
      inert={paneCovered()}
    />
  {/if}
{/snippet}

{#snippet secretModuleNav(afterOpen: () => void)}
  <LazyView chunk={secretNavChunk} quiet>
    {#snippet children(SecretNavButton)}
      <SecretNavButton
        active={router.route.kind === 'workspaceModule'}
        onOpen={(slug: string) => {
          if (workspace.info?.id)
            router.go({ kind: 'workspaceModule', workspaceId: workspace.info.id, slug });
          afterOpen();
        }}
      />
    {/snippet}
  </LazyView>
{/snippet}

<AppShell
  {workspace}
  {initialSearch}
  orgHref={administered.orgId ? router.href({ orgId: administered.orgId }) : undefined}
  adminHref={isOperatorAdmin ? router.href({ operatorAdmin: true }) : undefined}
  onOpenOperatorAdmin={isOperatorAdmin ? openRoute({ operatorAdmin: true }) : undefined}
  banner={reconsentStatus.required || deletionsWaiting.length > 0 ? banners : undefined}
  onSwitchWorkspace={(workspaceId: string) => {
    router.go({ workspaceId });
  }}
  onCreateOrganization={organizations ? createOrganization : undefined}
  readRecords={organizations ? (id: string) => organizations.workspaceRecords(id) : undefined}
  containerId={activeContainerId}
  meTime={router.route.kind === 'meTime'}
  timeHref={workspace.backend.time ? router.href({ meTime: true }) : undefined}
  onOpenTime={openRoute({ meTime: true })}
  todayHub={{
    active:
      router.route.kind === 'todayHub' ||
      (Boolean(workspace.backend.course) &&
        (router.route.kind === 'learningToday' || router.route.kind === 'reviewsToday')),
    onOpen: openRoute({ todayHub: true }),
  }}
  graph={pageNav('graph', workspace.backend.graph)}
  routines={pageNav('routines', workspace.backend.routines)}
  library={pageNav('library', workspace.backend.library)}
  goals={pageNav('goals', workspace.backend.goals)}
  catalog={pageNav('catalog', workspace.backend.catalogs)}
  secretNav={workspace.secretAccountingEnabled && workspace.backend.accountingData
    ? secretModuleNav
    : undefined}
  reader={pageNav('reader', readerIn(workspace.backend, workspace.info))}
  containerHref={(container: ContainerPlace) => router.href(placeRoute(container))}
  favoritePlaces={workspace.backend.favorites
    ? favoritePlaces(router, () => workspace.info?.id)
    : undefined}
  sharedHref={(boardId: string, readToken: string) => router.href({ boardId, readToken })}
  onOpenContainer={(container: ContainerPlace) => {
    router.openContainer(container);
  }}
  {locales}
  language={shownLanguage(workspace.settings.language)}
  autoLocale={browserLocale()}
  onChooseLanguage={(setting: string) => void chooseLanguage(setting)}
  onSignOut={account ? onSignOut : undefined}
  passwordChange={account
    ? {
        change: (oldPassword: string, newPassword: string) =>
          signedIn(async () => {
            await account.changePassword(oldPassword, newPassword);
            try {
              await passwordChanged(workspace, newPassword);
            } finally {
              davTokensRefreshKey += 1;
            }
          }),
        readDavTokenCount: () =>
          signedIn(() => account.davTokens().then((api) => api.list().then((list) => list.length))),
      }
    : undefined}
  accountSettings={privacy ? accountSettings : undefined}
  bind:settingsOpen={() => settingsOpen, closeSettings}
  bind:shortcutsOpen
  onWarm={warmPage}
>
  {#snippet search(shown: Workspace, trailing?: Snippet)}
    <TopBarTools
      workspace={shown}
      {router}
      {openWorkspaces}
      {onOpenLinked}
      onSso={(id: string) => onProvider(id)}
      onOpenShortcuts={() => (shortcutsOpen = true)}
      {trailing}
    />
  {/snippet}
  {#snippet children({ workspace: shown, addBoard }: PaneTools)}
    <WorkspacePane
      workspace={shown}
      {router}
      {refused}
      onAddBoard={addBoard}
      onOpenSettings={() => (settingsOpen = true)}
      onGoOn={() => {
        onClearRefusal();
        router.go({}, { replace: true });
      }}
      {onOpenLinked}
      {openWorkspaces}
      onSso={(orgId: string) => onProvider(orgId)}
    />
    <!-- After the pane: drawn at its foot, it comes after it when tabbing too. -->
    {#if account && (isOwnSpace(workspace.info) || passwordNoticeChunk.value)}
      {@const currentAccount = account}
      <LazyView chunk={passwordNoticeChunk} quiet>
        {#snippet children(PasswordNoticeHost)}
          <PasswordNoticeHost
            workspace={shown}
            account={currentAccount}
            {onProvider}
            davTokensRefreshKey={davNoticeRefreshKey}
            onOpenEmailSettings={openEmailSettings}
          />
        {/snippet}
      </LazyView>
    {/if}
  {/snippet}
</AppShell>
<Problems {workspace} />
<NextCardToast {workspace} />
<FileViewerHost
  regional={workspace.regional}
  onStudio={({ containerId, fileId }: FilePlace) => {
    if (workspace.info?.id) router.go({ workspaceId: workspace.info.id, containerId, fileId });
  }}
/>
