<!--
  Assembles the real `WorkspaceShellHost` inside Storybook using an in-memory
  `Router` and deterministic offline `createStoryWorld(...)` fixtures so every
  FVOCI screen can be inspected across all 6 viewports with zero network calls.
-->
<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';

  import { setViewedFileSource, viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
  import { writeStored } from '$lib/device-storage.ts';
  import { setFileSource } from '$lib/editor/files.ts';
  import { SIDEBAR_STORAGE_KEY } from '$lib/features/shell/sidebar-state.svelte.ts';
  import { setHangulSource } from '$lib/file-viewer/hangul.ts';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
  import { paneWidths } from '$lib/layout/pane-widths.svelte.ts';
  import { DEFAULT_REGIONAL_SETTINGS } from '$lib/logic/regional.ts';
  import { setRegionalSettings } from '$lib/regional.ts';
  import { fileSourceOf } from '$lib/state/file-source.ts';
  import { providePeople } from '$lib/state/people.ts';
  import { isOpen } from '$lib/state/workspace-entry.ts';
  import { Workspace } from '$lib/state/workspace.svelte.ts';

  import { followAddress } from '../../src/app/address.svelte.ts';
  import { Administered } from '../../src/app/administered.svelte.ts';
  import { forgetUnscoped, forgetUser } from '../../src/app/last-workspace.ts';
  import { forgetRecentPlaces } from '../../src/app/recent-places.ts';
  import {
    Router,
    shownContainerId,
    workspaceIdOf,
    type Route,
  } from '../../src/app/router.svelte.ts';
  import WorkspaceShellHost from '../../src/app/WorkspaceShellHost.svelte';

  import { STORY_READER_ID, STORY_TEAM_WS_ID } from './ids.ts';
  import { createStoryWorld, type StoryExtras, type StoryWorldBundle } from './world.ts';

  export type SidebarStoryState = 'default' | 'collapsed' | 'drawer-open';

  interface Props {
    route: Route;
    workspaceId?: string;
    personalLocked?: boolean;
    emptyWorkspace?: boolean;
    diaryWrittenToday?: boolean;
    /** What the world has beyond every story's, before anything reads it. */
    extras?: StoryExtras;
    sidebarState?: SidebarStoryState;
    settingsOpen?: boolean;
    shortcutsOpen?: boolean;
    /**
     * Writes what the browser keeps for the story, and gives back what takes it away. The shell
     * calls it once the one before it, of another language, has forgotten its own: a story's
     * `beforeEach` runs too early for that.
     */
    keep?: () => () => void;
    /** Opens what the story shows; `signal` aborts once the story is left. */
    onReady?: (root: HTMLElement, signal: AbortSignal) => Promise<void> | void;
  }

  let {
    route,
    workspaceId,
    personalLocked = false,
    emptyWorkspace = false,
    diaryWrittenToday = true,
    extras,
    sidebarState = 'default',
    settingsOpen: initialSettingsOpen = false,
    shortcutsOpen = false,
    keep,
    onReady,
  }: Props = $props();

  const router = new Router('', {
    initialRoute: untrack(() => route),
    memory: true,
  });

  let rootEl: HTMLElement | null = null;
  let bundle = $state.raw<StoryWorldBundle | undefined>(undefined);
  let workspace = $state.raw<Workspace | undefined>(undefined);
  let settingsOpen = $state(untrack(() => initialSettingsOpen));
  let ready = $state(false);
  let loadError = $state<string | null>(null);

  function captureRoot(element: HTMLElement): () => void {
    rootEl = element;
    return () => {
      if (rootEl === element) rootEl = null;
    };
  }

  function signedIn<T>(doing: () => Promise<T>): Promise<T> {
    return doing();
  }

  const administered = new Administered(
    () => workspace,
    () => bundle?.organizations,
  );

  followAddress(
    () => router,
    () => workspace,
  );

  const openWorkspaces = $derived(
    (workspace?.workspaces ?? [])
      .filter(isOpen)
      .map((one) => ({ ...one, href: router.href({ workspaceId: one.id }) })),
  );

  function resetShellStorage(mode: SidebarStoryState): void {
    paneWidths.resetAll();
    writeStored(SIDEBAR_STORAGE_KEY, mode === 'collapsed' ? 'collapsed' : null);
  }

  function applyStaticShellState(root: HTMLElement): void {
    if (sidebarState === 'drawer-open') {
      const shell = root.querySelector<HTMLElement>('[data-testid="app-shell"]');
      const state = shell?.dataset.sidebar;
      if (state !== 'fixed' && state !== 'drawer') {
        const trigger =
          root.querySelector<HTMLButtonElement>('[data-testid="open-sidebar"]') ??
          root.querySelector<HTMLButtonElement>('[data-testid="expand-sidebar"]');
        trigger?.click();
      }
    }
    if (shortcutsOpen) {
      window.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: '?',
          shiftKey: true,
          bubbles: true,
          cancelable: true,
        }),
      );
    }
  }

  onMount(() => {
    const shown = new AbortController();
    const isAlive = (): boolean => !shown.signal.aborted;
    resetShellStorage(sidebarState);
    const forgetKept = keep?.();

    const created = createStoryWorld({
      locale: getLocale() === 'ko' ? 'ko' : 'en',
      personalLocked,
      emptyWorkspace,
      diaryWrittenToday,
      extras,
    });
    const made = new Workspace({
      backend: created.backend,
      locale: getLocale,
      goneUserName: () => m.people_deleted_user(),
    });
    providePeople(made, {
      people: created.people,
      inviteLink: (token: string) => `${location.origin}${router.inviteHref(token)}`,
    });
    const files = fileSourceOf(
      created.backend,
      () => shownContainerId(router.route),
      (error) => {
        made.report('load', error);
      },
    );
    setViewedFileSource(files, () => Promise.resolve(true));

    bundle = created;

    const targetWorkspaceId = workspaceId ?? workspaceIdOf(route) ?? STORY_TEAM_WS_ID;
    created
      .seedAsync()
      .then(() => made.load(targetWorkspaceId))
      .then(async () => {
        if (!isAlive()) return;
        // Write sidebar state immediately before mounting `AppShell` so nothing can race it.
        resetShellStorage(sidebarState);
        workspace = made;
        await tick();
        const currentRoot = rootEl;
        if (!isAlive() || !currentRoot) return;
        applyStaticShellState(currentRoot);
        await tick();
        if (!isAlive()) return;
        if (onReady) {
          await onReady(currentRoot, shown.signal);
          await tick();
        }
        if (isAlive()) ready = true;
      })
      .catch((error: unknown) => {
        // What stops because the story was left is no failure of the one shown now.
        if (!isAlive()) return;
        console.error('ScreenShell load failed:', error);
        loadError = error instanceof Error ? error.message : String(error);
      });

    return () => {
      shown.abort();
      releaseOverlayEntries();
      viewing.forget();
      setFileSource({ url: () => undefined });
      setHangulSource(() => Promise.resolve(true));
      setRegionalSettings(DEFAULT_REGIONAL_SETTINGS);
      made.close();
      writeStored(SIDEBAR_STORAGE_KEY, null);
      paneWidths.resetAll();
      forgetKept?.();
      forgetRecentPlaces();
      forgetUnscoped();
      forgetUser(STORY_READER_ID);
    };
  });
</script>

<div
  {@attach captureRoot}
  class="h-dvh w-full overflow-hidden bg-background text-foreground"
  data-screen-ready={ready ? 'true' : undefined}
>
  {#if loadError}
    <div class="grid h-full place-items-center p-6 text-sm text-destructive" role="alert">
      {loadError}
    </div>
  {:else if workspace?.status === 'ready' && bundle}
    <WorkspaceShellHost
      {workspace}
      account={bundle.account}
      organizations={bundle.organizations}
      {administered}
      {router}
      initialSearch=""
      {openWorkspaces}
      refused={null}
      onClearRefusal={() => undefined}
      justLinked={false}
      linkedAsked={false}
      onOpenLinked={() => {
        settingsOpen = true;
      }}
      bind:settingsOpen
      {signedIn}
      onProvider={() => Promise.resolve()}
      onSignOut={() => undefined}
      onLeaveAccount={() => undefined}
    />
  {/if}
</div>
