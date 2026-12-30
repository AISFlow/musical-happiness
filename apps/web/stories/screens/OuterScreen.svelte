<!--
  Assembles outer pre-auth, public, shared, organization admin, and operator
  admin screens in Storybook with deterministic offline stubs and zero network
  fetches. Delegates workspace-shell routes (`OwnSpaceLocked`, `EmptyWorkspace`,
  `NotFound404`, `MigrationHub`, `DocumentStudio`) to `ScreenShell.svelte`.
-->
<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';

  import { viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
  import { setFileSource } from '$lib/editor/files.ts';
  import { setHangulSource } from '$lib/file-viewer/hangul.ts';
  import ConfirmEmailPage from '$lib/features/account/ConfirmEmailPage.svelte';
  import RequestPasswordPage from '$lib/features/account/RequestPasswordPage.svelte';
  import ResetPasswordPage from '$lib/features/account/ResetPasswordPage.svelte';
  import RevertEmailPage from '$lib/features/account/RevertEmailPage.svelte';
  import SignInPage from '$lib/features/account/SignInPage.svelte';
  import VerifyEmailPage from '$lib/features/account/VerifyEmailPage.svelte';
  import BookingApp from '$lib/features/booking/BookingApp.svelte';
  import FormApp from '$lib/features/forms/FormApp.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
  import { DEFAULT_REGIONAL_SETTINGS } from '$lib/logic/regional.ts';
  import { setRegionalSettings } from '$lib/regional.ts';
  import { isOpen } from '$lib/state/workspace-entry.ts';
  import { Workspace } from '$lib/state/workspace.svelte.ts';

  import { forgetUnscoped, forgetUser } from '../../src/app/last-workspace.ts';
  import OperatorAdminHost from '../../src/app/OperatorAdminHost.svelte';
  import OrgHost from '../../src/app/OrgHost.svelte';
  import PublicSitePage from '../../src/app/PublicSitePage.svelte';
  import { Router, type Route } from '../../src/app/router.svelte.ts';
  import SharedApp from '../../src/app/SharedApp.svelte';

  import {
    STORY_JOURNAL_ID,
    STORY_ORG_ID,
    STORY_READER_ID,
    STORY_TEAM_WS_ID,
    STORY_TRIP_ID,
    STORY_WIKI_ID,
    STORY_WIKI_PAGE_IDS,
    type StoryLocaleCode,
  } from './ids.ts';
  import { createStoryOperatorAdminApi } from './outer-operator.ts';
  import {
    createStoryLegalLinks,
    createStoryPublicBookings,
    createStoryPublicForms,
    createStorySharedLoader,
    createStorySignInOptions,
    createStorySiteReader,
    STORY_BOOKING_TOKEN,
    STORY_FORM_TOKEN,
    STORY_SITE_SLUG,
  } from './outer-stubs.ts';
  import ScreenShell from './ScreenShell.svelte';
  import { createStoryWorld, type StoryWorldBundle } from './world.ts';

  export type OuterScreenKind =
    | 'shell'
    | 'sign-in'
    | 'verify-email'
    | 'confirm-email'
    | 'password-forgot'
    | 'password-reset'
    | 'revert-email'
    | 'org-admin'
    | 'operator-admin'
    | 'public-site'
    | 'intake-form'
    | 'booking-page'
    | 'shared-wiki'
    | 'shared-journal'
    | 'shared-trip';

  interface Props {
    screen: OuterScreenKind;
    route?: Route;
    workspaceId?: string;
    personalLocked?: boolean;
    emptyWorkspace?: boolean;
    /** Opens what a story of the shell shows; `signal` aborts once the story is left. */
    onReady?: (root: HTMLElement, signal: AbortSignal) => Promise<void> | void;
  }

  let {
    screen,
    route,
    workspaceId,
    personalLocked = false,
    emptyWorkspace = false,
    onReady,
  }: Props = $props();

  const locale: StoryLocaleCode = getLocale() === 'ko' ? 'ko' : 'en';

  function initialRouteFor(kind: OuterScreenKind): Route {
    if (kind === 'org-admin') return { kind: 'org', orgId: STORY_ORG_ID };
    if (kind === 'operator-admin') return { kind: 'operatorAdmin' };
    if (kind === 'public-site') {
      return { kind: 'site', slug: STORY_SITE_SLUG, pageId: STORY_WIKI_PAGE_IDS.overview };
    }
    if (kind === 'shared-wiki') {
      return {
        kind: 'shared',
        boardId: STORY_WIKI_ID,
        viewId: STORY_WIKI_PAGE_IDS.overview,
        readToken: 'story-wiki-read-token',
      };
    }
    if (kind === 'shared-journal') {
      return {
        kind: 'shared',
        boardId: STORY_JOURNAL_ID,
        readToken: 'story-journal-read-token',
      };
    }
    if (kind === 'shared-trip') {
      return {
        kind: 'shared',
        boardId: STORY_TRIP_ID,
        readToken: 'story-trip-read-token',
      };
    }
    return { kind: 'workspace', workspaceId: STORY_TEAM_WS_ID };
  }

  const router = new Router('', {
    initialRoute: untrack(() => initialRouteFor(screen)),
    memory: true,
  });

  const needsWorkspace = untrack(() => screen === 'org-admin' || screen === 'operator-admin');
  let bundle = $state.raw<StoryWorldBundle | undefined>(undefined);
  let workspace = $state.raw<Workspace | undefined>(undefined);
  let ready = $state(untrack(() => !needsWorkspace));

  const openWorkspaces = $derived(
    (workspace?.workspaces ?? [])
      .filter(isOpen)
      .map((one) => ({ ...one, href: router.href({ workspaceId: one.id }) })),
  );

  const siteLoader = () => Promise.resolve(createStorySiteReader(locale));
  const formsPromise = Promise.resolve(createStoryPublicForms(locale));
  const bookingsPromise = Promise.resolve(createStoryPublicBookings(locale));
  const sharedLoader = createStorySharedLoader(locale);
  const operatorApiLoader = () => Promise.resolve(createStoryOperatorAdminApi(locale));

  onMount(() => {
    if (screen === 'shell') return undefined;
    let alive = true;
    const isAlive = (): boolean => alive;
    let made: Workspace | undefined;

    if (needsWorkspace) {
      const created = createStoryWorld({ locale });
      made = new Workspace({
        backend: created.backend,
        locale: getLocale,
        goneUserName: () => m.people_deleted_user(),
      });
      bundle = created;
      created
        .seedAsync()
        .then(() => made?.load(STORY_TEAM_WS_ID))
        .then(async () => {
          if (!isAlive()) return;
          workspace = made;
          await tick();
          if (isAlive()) ready = true;
        })
        .catch((error: unknown) => {
          console.error('OuterScreen load failed:', error);
        });
    }

    return () => {
      alive = false;
      releaseOverlayEntries();
      viewing.forget();
      setFileSource({ url: () => undefined });
      setHangulSource(() => Promise.resolve(true));
      setRegionalSettings(DEFAULT_REGIONAL_SETTINGS);
      made?.close();
      forgetUnscoped();
      forgetUser(STORY_READER_ID);
    };
  });
</script>

{#if screen === 'shell' && route}
  <ScreenShell {route} {workspaceId} {personalLocked} {emptyWorkspace} {onReady} />
{:else}
  <div
    class="min-h-dvh w-full bg-background text-foreground"
    data-screen-ready={ready ? 'true' : undefined}
  >
    {#if screen === 'sign-in'}
      <SignInPage
        onSignIn={() => Promise.resolve()}
        onPasskeySignIn={() => Promise.resolve()}
        onRegister={() => Promise.resolve('made')}
        optionsOf={() => Promise.resolve(createStorySignInOptions(locale))}
        legalOf={() => Promise.resolve(createStoryLegalLinks())}
        onOidcStart={() => Promise.resolve()}
        forgotHref="#password-forgot"
      />
    {:else if screen === 'verify-email'}
      <VerifyEmailPage
        confirming={undefined}
        homeHref="#sign-in"
        resend={() => Promise.resolve()}
        onPassword={() => undefined}
      />
    {:else if screen === 'confirm-email'}
      <ConfirmEmailPage
        token="story-confirm-token"
        confirm={() => Promise.resolve()}
        homeHref="#sign-in"
      />
    {:else if screen === 'password-forgot'}
      <RequestPasswordPage
        available={Promise.resolve(true)}
        request={() => Promise.resolve()}
        email="hana@example.test"
        homeHref="#sign-in"
      />
    {:else if screen === 'password-reset'}
      <ResetPasswordPage
        token="story-reset-token"
        homeHref="#sign-in"
        complete={() => Promise.resolve()}
      />
    {:else if screen === 'revert-email'}
      <RevertEmailPage
        token="story-revert-token"
        revert={() => Promise.resolve('hana@example.test')}
        homeHref="#sign-in"
        resetHref={() => '#password-forgot'}
      />
    {:else if screen === 'org-admin' && workspace?.status === 'ready' && bundle}
      <OrgHost
        {workspace}
        account={bundle.account}
        organizations={bundle.organizations}
        orgId={STORY_ORG_ID}
        {router}
        {openWorkspaces}
        onSso={() => Promise.resolve()}
        onOpenLinked={() => undefined}
      />
    {:else if screen === 'operator-admin' && workspace?.status === 'ready' && bundle}
      {@const currentBundle = bundle}
      <OperatorAdminHost
        {workspace}
        loadApi={operatorApiLoader}
        security={() => currentBundle.account.security()}
        {router}
        onPoliciesUpdated={() => undefined}
      />
    {:else if screen === 'public-site'}
      <PublicSitePage {router} loadSite={siteLoader} />
    {:else if screen === 'intake-form'}
      <FormApp forms={formsPromise} token={STORY_FORM_TOKEN} />
    {:else if screen === 'booking-page'}
      <BookingApp bookings={bookingsPromise} token={STORY_BOOKING_TOKEN} />
    {:else if screen === 'shared-wiki' || screen === 'shared-journal' || screen === 'shared-trip'}
      <SharedApp {router} loadShared={sharedLoader} />
    {/if}
  </div>
{/if}
