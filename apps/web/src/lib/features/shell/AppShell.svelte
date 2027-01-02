<!--
  The frame of the workspace: the sidebar (`SidebarStrip` / `Sidebar`), the top
  bar (`TopBar`), and the pane (`children`), with dialogs in `ShellDialogs.svelte`.
  What the drawer opens over the page (the settings, the search) opens once
  the drawer has closed and given its entry of the history back.
-->
<script module lang="ts">
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  /** What the shell lends the page beside it. */
  export interface PaneTools {
    workspace: Workspace;
    /** Opens the picker of what to make; none for a guest, who makes nothing. */
    addBoard: (() => void) | undefined;
  }
</script>

<script lang="ts">
  import { tick, untrack, type Snippet } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import { focusRevealed } from '$lib/focus.ts';
  import { sidebarShape } from '$lib/layout/presentation.ts';
  import { paneWidths, SIDEBAR_WIDTH } from '$lib/layout/pane-widths.svelte.ts';
  import PaneResizer from '$lib/layout/PaneResizer.svelte';
  import { paneCovered, shellCovered } from '$lib/layout/over-pane.svelte.ts';
  import { page, pane } from '$lib/layout/room.svelte.ts';
  import type { Favorite } from '$lib/state/favorite-types.ts';
  import { whileHere } from '$lib/state/here.ts';
  import {
    createFromTemplate,
    type ContainerDraft,
    type NewKind,
  } from '$lib/state/new-container.ts';
  import { isGuest } from '$lib/state/people.ts';
  import type { AuditRecord } from '$lib/state/organization.ts';

  import './shell-print.css';
  import { devReadout } from './dev.svelte.ts';
  import { otherOverlayOpen } from './drawer-handoff.ts';
  import { shellLayout } from './layout.ts';
  import { makeNew } from './new-container.ts';
  import type { PasswordChangeActions } from './password-change.ts';
  import ShellDialogs from './ShellDialogs.svelte';
  import { providePeopleOpener } from './people-opener.svelte.ts';
  import { provideSearchOpener } from './search-opener.svelte.ts';
  import { togglesShortcuts } from './shortcuts-keys.ts';
  import { SidebarDrawer } from './sidebar-drawer.svelte.ts';
  import { SidebarState } from './sidebar-state.svelte.ts';
  import Sidebar from './Sidebar.svelte';
  import type { NavPage } from './SidebarPages.svelte';
  import SidebarPanel from './SidebarPanel.svelte';
  import type { FavoritePlaces } from './favorite-places.ts';
  import SidebarStrip from './SidebarStrip.svelte';
  import TopBar from './TopBar.svelte';
  import { undoKey } from './undo-keys.ts';

  interface Props {
    workspace: Workspace;
    initialSearch?: string | undefined;
    containerId: string | undefined;
    meTime?: boolean;
    timeHref?: string | undefined;
    onOpenTime?: (() => void) | undefined;
    todayHub?: { active: boolean; onOpen: () => void } | undefined;
    myWork?: { active: boolean; onOpen: () => void } | undefined;
    graph?: { active: boolean; onOpen: () => void } | undefined;
    routines?: { active: boolean; onOpen: () => void } | undefined;
    goals?: { active: boolean; onOpen: () => void } | undefined;
    catalog?: { active: boolean; onOpen: () => void } | undefined;
    secretNav?: Snippet<[() => void]> | undefined;
    reader?: { active: boolean; onOpen: () => void } | undefined;
    library?: { active: boolean; onOpen: () => void } | undefined;
    reviewsToday?: boolean;
    learningToday?: boolean;
    containerHref: (container: ContainerPlace) => string;
    /** Where the reader's stars lead (`SidebarFavorites`); none, no stars in the sidebar. */
    favoritePlaces?: FavoritePlaces | undefined;
    sharedHref: (containerId: string, readToken: string) => string;
    onOpenContainer: (container: ContainerPlace) => void;
    locales?: readonly string[];
    language?: string;
    autoLocale?: string;
    onChooseLanguage?: (setting: string) => void;
    onSignOut?: () => void;
    passwordChange?: PasswordChangeActions | undefined;
    accountSettings?: Snippet;
    settingsOpen?: boolean;
    shortcutsOpen?: boolean;
    orgHref?: string;
    adminHref?: string | undefined;
    onOpenOperatorAdmin?: (() => void) | undefined;
    banner?: Snippet | undefined;
    onSwitchWorkspace?: (workspaceId: string) => void;
    onCreateOrganization?: (name: string) => Promise<void>;
    readRecords?: (workspaceId: string) => Promise<AuditRecord[]>;
    search?: Snippet<[Workspace, Snippet | undefined]>;
    /** Fetches ahead the page of a kind of container, of Today or of the graph. */
    onWarm?: ((page: NavPage) => void) | undefined;
    children: Snippet<[PaneTools]>;
  }

  let {
    workspace,
    initialSearch,
    containerId,
    meTime = false,
    timeHref,
    onOpenTime,
    todayHub,
    myWork,
    graph,
    routines,
    goals,
    catalog,
    secretNav,
    reader,
    library,
    reviewsToday = false,
    learningToday = false,
    containerHref,
    favoritePlaces,
    sharedHref,
    onOpenContainer,
    locales,
    language,
    autoLocale,
    onChooseLanguage,
    onSignOut,
    passwordChange,
    accountSettings,
    settingsOpen = $bindable(false),
    shortcutsOpen = $bindable(false),
    orgHref,
    adminHref,
    onOpenOperatorAdmin,
    banner,
    onSwitchWorkspace,
    onCreateOrganization,
    readRecords,
    search,
    onWarm,
    children,
  }: Props = $props();

  untrack(() => {
    devReadout.start(initialSearch ?? location.search);
  });

  const sidebar = new SidebarState();
  providePeopleOpener();
  const searching = provideSearchOpener();
  const stage = $derived(page.stage);
  const layout = $derived(shellLayout(sidebarShape(stage), sidebar.collapsed));

  let shell = $state<HTMLElement | null>(null);
  let panel = $state<HTMLElement | null>(null);
  const drawer = new SidebarDrawer(
    sidebar,
    () => layout.drawer,
    () => panel,
  );
  const drawerOut = $derived(drawer.out);
  let mainPane = $state<HTMLElement | null>(null);
  let recordsOpen = $state(false);
  const worksHere = $derived(workspace.workspaces.some((one) => one.id === workspace.info?.id));

  function skipToMain(event: MouseEvent): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    focusRevealed(mainPane, { preventScroll: true });
  }

  async function focusOn(testId: string): Promise<void> {
    await tick();
    focusRevealed(shell?.querySelector<HTMLElement>(`[data-testid="${testId}"]`));
  }

  function expand(event: Event): void {
    if (layout.drawer) {
      drawer.open(event);
    } else {
      sidebar.setCollapsed(false);
      void focusOn('close-sidebar');
    }
  }

  function closeList(): void {
    if (layout.list === 'beside') {
      sidebar.setCollapsed(true);
      void focusOn('expand-sidebar');
    } else {
      drawer.close();
    }
  }

  function openContainer(container: ContainerPlace): void {
    onOpenContainer(container);
    drawer.close();
  }

  function openSettings(): void {
    drawer.afterClosed(() => {
      settingsOpen = true;
    });
  }

  /** From a drawer the focus goes back to what opened the drawer: the button is gone with it. */
  function openSearch(from: HTMLElement): void {
    if (drawerOut) drawer.afterClosed(() => void searching.open());
    else searching.open(from);
  }

  let picking = $state(false);
  const addBoard = (): void => {
    picking = true;
  };
  /** Makes a new board, wiki, course or diary as the window of new things asked, and opens it. */
  async function addNew(kind: NewKind, draft: ContainerDraft): Promise<void> {
    const made = await whileHere(workspace, () => makeNew(workspace, kind, draft));
    if (made) openContainer(made);
  }
  async function addFromTemplate(template: Container, draft: ContainerDraft): Promise<void> {
    const made = await whileHere(workspace, () =>
      createFromTemplate(workspace, template.id, draft),
    );
    if (made) openContainer(made);
  }

  $effect(() => {
    if (shortcutsOpen && (workspace.entered !== 'ready' || !workspace.info)) {
      shortcutsOpen = false;
    }
  });

  function onkeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape' && drawer.escape(event)) return;
    if (togglesShortcuts(event)) {
      if (shortcutsOpen) {
        event.preventDefault();
        shortcutsOpen = false;
        return;
      }
      if (workspace.entered === 'ready' && workspace.info && !otherOverlayOpen()) {
        event.preventDefault();
        shortcutsOpen = true;
      }
      return;
    }
    const asked = undoKey(event);
    if (!asked) return;
    event.preventDefault();
    if (asked === 'undo') void workspace.undoLast();
    else void workspace.redoLast();
  }
</script>

<svelte:window {onkeydown} />

<div
  bind:this={shell}
  data-testid="app-shell"
  data-stage={stage}
  data-sidebar={layout.list === 'beside' ? 'fixed' : drawerOut ? 'drawer' : 'closed'}
  class="flex h-[calc(100dvh-var(--safe-top))] min-h-0 overflow-hidden"
>
  <a
    href="#main-content"
    data-testid="skip-to-main"
    data-print-hide
    inert={drawerOut || paneCovered() || undefined}
    class="sr-only focus:not-sr-only focus:fixed focus:top-[calc(var(--safe-top)+0.5rem)] focus:left-[calc(var(--safe-left)+0.5rem)] focus:z-50 focus:inline-flex focus:items-center focus:rounded-md focus:border focus:border-border focus:bg-background focus:px-3 focus:py-2 focus:text-sm focus:font-medium focus:text-foreground focus:shadow-md focus:ring-2 focus:ring-ring focus:outline-none roomy:focus:min-h-touch"
    onclick={skipToMain}
  >
    {m.shell_skip_to_main()}
  </a>

  <SidebarStrip
    {workspace}
    {containerId}
    {meTime}
    {timeHref}
    onOpenTime={sidebar.closeDrawerThen(onOpenTime)}
    todayHub={sidebar.drawerEntry(todayHub)}
    {containerHref}
    hidden={!layout.strip}
    inert={drawerOut || paneCovered()}
    onOpenContainer={openContainer}
    onExpand={expand}
    onAddBoard={addBoard}
    onOpenSettings={openSettings}
  />

  <SidebarPanel
    list={layout.list}
    {drawerOut}
    bind:panel
    onCloseDrawer={() => {
      drawer.close();
    }}
  >
    <Sidebar
      {workspace}
      {containerId}
      {meTime}
      {timeHref}
      onOpenTime={sidebar.closeDrawerThen(onOpenTime)}
      todayHub={sidebar.drawerEntry(todayHub)}
      myWork={sidebar.drawerEntry(myWork)}
      graph={sidebar.drawerEntry(graph)}
      routines={sidebar.drawerEntry(routines)}
      goals={sidebar.drawerEntry(goals)}
      catalog={sidebar.drawerEntry(catalog)}
      {secretNav}
      onSecretNavOpened={() => {
        drawer.close();
      }}
      reader={sidebar.drawerEntry(reader)}
      library={sidebar.drawerEntry(library)}
      {containerHref}
      favoritePlaces={favoritePlaces && {
        href: favoritePlaces.href,
        open: (favorite: Favorite) => {
          favoritePlaces.open(favorite);
          drawer.close();
        },
      }}
      beside={layout.list === 'beside'}
      onOpenContainer={openContainer}
      onClose={closeList}
      onAddBoard={addBoard}
      onOpenSettings={openSettings}
      {orgHref}
      onOpenOperatorAdmin={sidebar.closeDrawerThen(onOpenOperatorAdmin)}
      {onSwitchWorkspace}
      {onCreateOrganization}
      onOpenSearch={searching.attached ? openSearch : undefined}
      onWarmSearch={() => {
        searching.warm();
      }}
      {onWarm}
    />
  </SidebarPanel>

  <!-- Not while something covers the shell (the document studio): it would take the focus. -->
  {#if layout.list === 'beside' && !shellCovered()}
    <PaneResizer
      testId="sidebar-resizer"
      label={m.shell_resize_sidebar()}
      value={paneWidths.sidebar}
      min={SIDEBAR_WIDTH.min}
      max={SIDEBAR_WIDTH.max}
      onChange={(px: number) => {
        paneWidths.setSidebarWidth(px);
      }}
      onReset={() => {
        paneWidths.resetSidebarWidth();
      }}
    />
  {/if}

  <main
    bind:this={mainPane}
    id="main-content"
    class="@container/pane flex min-w-0 flex-1 flex-col outline-none"
    tabindex="-1"
    inert={drawerOut}
    {@attach pane.attach}
  >
    <TopBar
      {workspace}
      {containerId}
      {meTime}
      todayHub={todayHub?.active === true}
      {reviewsToday}
      {learningToday}
      {sharedHref}
      menuButton={layout.menuButton}
      onOpenSidebar={(event: Event) => {
        drawer.open(event);
      }}
      {search}
      onOpenShortcuts={workspace.entered === 'ready' && workspace.info
        ? () => {
            shortcutsOpen = true;
          }
        : undefined}
      inert={paneCovered()}
    />
    {@render banner?.()}
    <div class="relative min-h-0 flex-1">
      {@render children({ workspace, addBoard: isGuest(workspace) ? undefined : addBoard })}
    </div>
  </main>
</div>

<ShellDialogs
  {workspace}
  bind:picking
  bind:settingsOpen
  bind:recordsOpen
  bind:shortcutsOpen
  {worksHere}
  {locales}
  {language}
  {autoLocale}
  {onChooseLanguage}
  {onSignOut}
  {passwordChange}
  {accountSettings}
  {adminHref}
  {onOpenOperatorAdmin}
  {containerHref}
  onOpenContainer={openContainer}
  onCreate={(kind: NewKind, draft: ContainerDraft) => void addNew(kind, draft)}
  onFromTemplate={(template: Container, draft: ContainerDraft) =>
    void addFromTemplate(template, draft)}
  {readRecords}
/>
