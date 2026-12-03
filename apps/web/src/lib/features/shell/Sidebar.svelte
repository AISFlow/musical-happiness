<!--
  The sidebar: workspace switcher, search, categories with their containers,
  and footer navigation/actions (`SidebarDialogs.svelte` holds the dialogs).
  As a drawer (a phone), its head also names the space the reader is in: the
  top bar there keeps its room for the title, and names no shared space. A
  phone's height is the list's: Today and the graph stand side by side, and
  the tools of the workspace (`SidebarTools`) end the list that scrolls, with
  only "Add", the workspaces and the account pinned at the foot.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';

  import LockIcon from '@lucide/svelte/icons/lock';
  import PanelLeftCloseIcon from '@lucide/svelte/icons/panel-left-close';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import SearchIcon from '@lucide/svelte/icons/search';
  import SunIcon from '@lucide/svelte/icons/sun';
  import WaypointsIcon from '@lucide/svelte/icons/waypoints';
  import XIcon from '@lucide/svelte/icons/x';

  import Avatar from '$lib/components/avatar/Avatar.svelte';
  import BrandMark from '$lib/components/brand/BrandMark.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import {
    containerTrash,
    firstDiary,
    isGuest,
    isOwnSpace,
    organizationNames,
    peopleOf,
    whileHere,
    type Category,
    type Trash,
    type Workspace,
  } from '$lib/state/index.ts';
  import { Input } from '$lib/ui/input/index.js';

  import { BoardSearch } from './board-search.svelte.ts';
  import { openContainerOf } from './open-container.ts';
  import type { SidebarAsked } from './sidebar-actions.ts';
  import { PeopleOpener, peopleOpener } from './people-opener.svelte.ts';
  import SidebarDialogs from './SidebarDialogs.svelte';
  import type { FavoritePlaces } from './favorite-places.ts';
  import SidebarList from './SidebarList.svelte';
  import SidebarNavButton from './SidebarNavButton.svelte';
  import SidebarTools from './SidebarTools.svelte';
  import { spaceName } from './space-names.ts';
  import WorkspaceSwitcher from './WorkspaceSwitcher.svelte';

  interface Props {
    workspace: Workspace;
    containerId: string | undefined;
    meTime?: boolean;
    timeHref?: string | undefined;
    onOpenTime?: (() => void) | undefined;
    todayHub?: { active: boolean; onOpen: () => void } | undefined;
    /** The knowledge graph of the workspace; none of an own space. */
    graph?: { active: boolean; onOpen: () => void } | undefined;
    containerHref: (container: ContainerPlace) => string;
    /** Where the reader's stars lead; none, no stars. */
    favoritePlaces?: FavoritePlaces | undefined;
    beside: boolean;
    onOpenContainer: (container: ContainerPlace) => void;
    onClose: () => void;
    onAddBoard: () => void;
    onOpenSettings: () => void;
    orgHref?: string | undefined;
    onOpenOperatorAdmin?: (() => void) | undefined;
    onSwitchWorkspace?: ((workspaceId: string) => void) | undefined;
    onCreateOrganization?: ((name: string) => Promise<void>) | undefined;
  }

  let {
    workspace,
    containerId,
    meTime = false,
    timeHref,
    onOpenTime,
    todayHub,
    graph,
    containerHref,
    favoritePlaces,
    beside,
    onOpenContainer,
    onClose,
    onAddBoard,
    onOpenSettings,
    orgHref,
    onOpenOperatorAdmin,
    onSwitchWorkspace,
    onCreateOrganization,
  }: Props = $props();

  const shown = $derived(workspace.info ?? workspace.closed);
  const ownSpace = $derived(isOwnSpace(shown));
  const orgNames = $derived(organizationNames(workspace));
  /** The space's name, as the top bar of a wide pane says it. */
  const spaceShown = $derived(
    spaceName(shown, workspace.workspaces, (orgId: string | undefined) => orgNames.of(orgId)),
  );
  const hasWorkspaceSwitcher = $derived(
    Boolean(onSwitchWorkspace && (workspace.workspaces.length > 1 || onCreateOrganization)),
  );
  $effect(() => {
    orgNames.follow(workspace.workspaces);
  });

  let query = $state('');
  const boardSearch = new BoardSearch(async (text) =>
    isGuest(workspace)
      ? []
      : (await workspace.searchBoards(text)).filter((board) =>
          workspace.workspaces.some((one) => one.id === board.workspaceId),
        ),
  );
  onDestroy(() => {
    boardSearch.stop();
  });

  function setQuery(text: string): void {
    query = text;
    boardSearch.run(text);
  }

  const myName = $derived(
    (workspace.me && workspace.userName(workspace.me.id)) ?? m['centerPanel.unknown-user'](),
  );

  /** What the store of the container on the page says the reader may do with it. */
  const opened = $derived(openContainerOf(workspace, containerId));
  /** Today and the graph, each where the reader has it: side by side in a drawer with both. */
  const hubShown = $derived(Boolean(todayHub && workspace.me?.id));
  const graphShown = $derived(Boolean(graph && !ownSpace && workspace.me?.id));

  const firstDiaryOffered = $derived(
    ownSpace &&
      workspace.backend.diary !== undefined &&
      !workspace.containers.some((one) => one.kind === 'diary'),
  );

  async function openFirstDiary(): Promise<void> {
    const made = await whileHere(workspace, () => firstDiary(workspace));
    if (made) onOpenContainer(made);
  }

  let naming = $state.raw<{ mode: 'create' } | { mode: 'rename'; category: Category }>({
    mode: 'create',
  });
  let namingOpen = $state(false);

  function submitName(name: string): void {
    if (naming.mode === 'create') void workspace.createCategory(name);
    else if (name !== naming.category.name) void workspace.renameCategory(naming.category.id, name);
  }

  const access = $derived(peopleOf(workspace));
  /** The shell's, which other parts open too; one of its own on a sidebar alone. */
  const people = peopleOpener() ?? new PeopleOpener();
  let trashOpen = $state(false);
  let trash = $state.raw<Trash | undefined>(undefined);

  function openTrash(): void {
    trash = containerTrash(workspace);
    trashOpen = true;
    void trash.read();
  }

  let asked = $state.raw<SidebarAsked | undefined>(undefined);
  let askOpen = $state(false);
  let copyingContainer = $state.raw<Container | undefined>(undefined);
  let copyOpen = $state(false);

  async function deleteContainer(container: Container): Promise<void> {
    const here = await whileHere(workspace, async () => {
      await workspace.deleteContainer(container.id);
      return true;
    });
    if (
      !here ||
      container.id !== containerId ||
      workspace.containers.some((left) => left.id === container.id)
    ) {
      return;
    }
    const next = workspace.sidebar.flatMap((entry) => entry.containers)[0];
    if (next) onOpenContainer(next);
  }

  async function templateFromBoard(boardId: string): Promise<void> {
    const made = await whileHere(workspace, () => workspace.createTemplateFromBoard(boardId));
    if (made) onOpenContainer(made);
  }

  async function duplicateContainer(containerId: string): Promise<void> {
    const made = await whileHere(workspace, () => workspace.duplicateContainer(containerId));
    if (made) onOpenContainer(made);
  }

  function confirmed(): void {
    if (asked?.kind === 'container') void deleteContainer(asked.container);
    else if (asked?.kind === 'category') void workspace.deleteCategory(asked.category.id);
  }
</script>

<div class="flex shrink-0 items-center gap-1 px-2 pt-2 pb-1">
  <div
    data-testid="sidebar-brand"
    translate="no"
    class="flex min-w-0 flex-1 items-center gap-2 px-2 select-none"
  >
    <BrandMark class="size-6" />
    <span class="min-w-0 truncate text-lg font-semibold tracking-tight">FVOCI</span>
  </div>
  <IconButton
    label={beside ? m.shell_collapse_sidebar() : m.shell_close_sidebar()}
    data-testid="close-sidebar"
    onclick={onClose}
  >
    {#if beside}<PanelLeftCloseIcon />{:else}<XIcon />{/if}
  </IconButton>
</div>
{#if !beside && shown}
  <p
    class="flex min-w-0 shrink-0 items-center gap-1.5 px-4 pb-1 text-sm text-muted-foreground"
    data-testid="sidebar-space"
  >
    {#if ownSpace}<LockIcon class="size-4 shrink-0" aria-hidden="true" />{/if}
    <span class="min-w-0 truncate" title={spaceShown}>{spaceShown}</span>
  </p>
{/if}

<div class="relative shrink-0 px-2 py-1">
  <SearchIcon
    class="pointer-events-none absolute top-1/2 left-4.5 size-4 -translate-y-1/2 text-muted-foreground"
    aria-hidden="true"
  />
  <Input
    bind:value={query}
    type="text"
    inputmode="search"
    enterkeyhint="search"
    autocomplete="off"
    autocapitalize="off"
    spellcheck={false}
    aria-label={m.shell_find_board()}
    placeholder={m.shell_find_board()}
    data-testid="sidebar-search"
    oninput={(event: Event) => {
      boardSearch.run((event.currentTarget as HTMLInputElement).value);
    }}
    class="bg-background pr-9 pl-8 roomy:h-touch roomy:pr-12 roomy:text-base"
    onkeydown={(event: KeyboardEvent) => {
      if (event.key !== 'Escape' || query === '') return;
      event.preventDefault();
      setQuery('');
    }}
  />
  {#if query !== ''}
    <IconButton
      label={m.shell_find_board_clear()}
      class="absolute top-1 right-2 text-muted-foreground"
      onclick={() => {
        setQuery('');
      }}
    >
      <XIcon />
    </IconButton>
  {/if}
</div>

{#snippet hub()}
  {#if todayHub}
    <SidebarNavButton
      testId="open-today-hub"
      active={todayHub.active}
      label={m.today_hub_title()}
      onclick={todayHub.onOpen}
      icon={SunIcon}
    />
  {/if}
{/snippet}
{#snippet graphButton()}
  {#if graph}
    <SidebarNavButton
      testId="open-graph"
      active={graph.active}
      label={m.shell_graph()}
      onclick={graph.onOpen}
      icon={WaypointsIcon}
    />
  {/if}
{/snippet}
{#if !beside && hubShown && graphShown}
  <div class="grid shrink-0 grid-cols-2 gap-1 px-2 pb-1">
    {@render hub()}
    {@render graphButton()}
  </div>
{:else}
  {#if hubShown}<div class="shrink-0 px-2 pb-1">{@render hub()}</div>{/if}
  {#if graphShown}<div class="shrink-0 px-2 pb-1">{@render graphButton()}</div>{/if}
{/if}

{#snippet tools(part: 'diary' | 'rest' | 'drawer')}
  <SidebarTools
    {workspace}
    {part}
    {ownSpace}
    {firstDiaryOffered}
    {meTime}
    {timeHref}
    {orgHref}
    onOpenDiary={() => void openFirstDiary()}
    onOpenTrash={openTrash}
    onOpenPeople={() => {
      people.open = true;
    }}
    {onOpenTime}
    {onOpenOperatorAdmin}
  />
{/snippet}
{#snippet drawerTools()}
  {@render tools('drawer')}
{/snippet}

<nav class="flex min-h-0 flex-1 flex-col" aria-label={m.shell_boards()}>
  <SidebarList
    {workspace}
    {containerId}
    {containerHref}
    {favoritePlaces}
    {query}
    found={boardSearch.found}
    searching={boardSearch.pending}
    canDeleteOpenContainer={opened.canDelete}
    openContainerJoinable={opened.joinable}
    footer={beside ? undefined : drawerTools}
    {onOpenContainer}
    onNewCategory={() => {
      naming = { mode: 'create' };
      namingOpen = true;
    }}
    onRenameCategory={(category: Category) => {
      naming = { mode: 'rename', category };
      namingOpen = true;
    }}
    onDeleteCategory={(category: Category) => {
      asked = { kind: 'category', category };
      askOpen = true;
    }}
    onTemplateFromBoard={(id: string) => void templateFromBoard(id)}
    onDuplicateContainer={(id: string) => void duplicateContainer(id)}
    onCopyToWorkspace={(container: Container) => {
      copyingContainer = container;
      copyOpen = true;
    }}
    onDeleteContainer={(container: Container) => {
      asked = { kind: 'container', container };
      askOpen = true;
    }}
  />
</nav>

<div class="shrink-0 border-t p-2 pb-[calc(0.5rem+var(--safe-bottom))]">
  {#if beside}{@render tools('diary')}{/if}
  {#if workspace.info && !isGuest(workspace)}
    <button
      type="button"
      data-testid="add-board"
      class="flex min-h-8 w-full items-center gap-2 rounded-md px-2 text-left hover:bg-sidebar-accent roomy:min-h-touch"
      onclick={onAddBoard}
    >
      <PlusIcon class="size-5 shrink-0 p-0.5" aria-hidden="true" />
      <span class="min-w-0 flex-1 truncate">{m.shell_add_board()}</span>
    </button>
  {/if}
  {#if beside}{@render tools('rest')}{/if}
  {#if hasWorkspaceSwitcher && onSwitchWorkspace}
    <div class="mt-1 border-t pt-1 first:mt-0 first:border-t-0 first:pt-0">
      <WorkspaceSwitcher
        workspaces={workspace.workspaces}
        current={shown?.id}
        orgName={(orgId: string | undefined) => orgNames.of(orgId)}
        onSwitch={onSwitchWorkspace}
        {onCreateOrganization}
      />
    </div>
  {/if}
  <button
    type="button"
    data-testid="open-settings"
    aria-label={m.shell_account_of({ name: myName })}
    aria-haspopup="dialog"
    class="flex min-h-8 w-full items-center gap-2 rounded-md px-2 text-left hover:bg-sidebar-accent roomy:min-h-touch"
    onclick={onOpenSettings}
  >
    <Avatar
      name={myName}
      colorKey={workspace.me?.id}
      locale={workspace.locale}
      decorative
      class="size-5"
    />
    <span class="min-w-0 flex-1 truncate">{myName}</span>
  </button>
</div>

<SidebarDialogs
  {workspace}
  {access}
  bind:peopleOpen={people.open}
  {trash}
  bind:trashOpen
  {naming}
  bind:namingOpen
  onSubmitName={submitName}
  {asked}
  bind:askOpen
  onConfirmDelete={confirmed}
  {copyingContainer}
  bind:copyOpen
  onCopiedToWorkspace={onOpenContainer}
/>
