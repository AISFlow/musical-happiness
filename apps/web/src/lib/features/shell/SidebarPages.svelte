<!--
  The pages of the workspace in the sidebar (`Sidebar.svelte`), each where the reader
  has it: Today and the graph (side by side in a balanced 2-item row in a drawer with
  both), the reader's work, the routines, the goals, the catalogs, the operator's modules (`secretNav`),
  the reader and the paper library. The pointer coming over one, or the focus coming
  to it, fetches its page ahead (`onWarm`).
-->
<script module lang="ts">
  import type { ContainerKind } from '$lib/logic/wire.ts';

  /** A page the sidebar fetches ahead: of a kind of container, Today, or the workspace's. */
  export type NavPage =
    ContainerKind | 'today' | 'my-work' | 'graph' | 'routines' | 'goals' | 'reader' | 'library';
</script>

<script lang="ts">
  import BookHeartIcon from '@lucide/svelte/icons/book-heart';
  import BookOpenIcon from '@lucide/svelte/icons/book-open';
  import BookOpenTextIcon from '@lucide/svelte/icons/book-open-text';
  import ListChecksIcon from '@lucide/svelte/icons/list-checks';
  import SproutIcon from '@lucide/svelte/icons/sprout';
  import SunIcon from '@lucide/svelte/icons/sun';
  import TargetIcon from '@lucide/svelte/icons/target';
  import WaypointsIcon from '@lucide/svelte/icons/waypoints';
  import type { Snippet } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isGuest } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import SidebarNavButton from './SidebarNavButton.svelte';

  interface Props {
    workspace: Workspace;
    /** The space shown is the reader's own. */
    ownSpace: boolean;
    beside: boolean;
    todayHub?: { active: boolean; onOpen: () => void } | undefined;
    /** The reader's cards of every board of the workspace, a guest's too. */
    myWork?: { active: boolean; onOpen: () => void } | undefined;
    /** The knowledge graph of the workspace; none of an own space. */
    graph?: { active: boolean; onOpen: () => void } | undefined;
    /** The routines of the workspace, own space included. */
    routines?: { active: boolean; onOpen: () => void } | undefined;
    /** The goals of the workspace; none for a guest. */
    goals?: { active: boolean; onOpen: () => void } | undefined;
    /** The taste and place catalogs of the workspace, the own space's too. */
    catalog?: { active: boolean; onOpen: () => void } | undefined;
    /** Optional lazy navigation entry for operator-enabled workspace modules. */
    secretNav?: Snippet<[() => void]> | undefined;
    onSecretNavOpened?: (() => void) | undefined;
    /** The reader of the workspace; none of an own space, none for a guest. */
    reader?: { active: boolean; onOpen: () => void } | undefined;
    /** The paper library of the workspace. */
    library?: { active: boolean; onOpen: () => void } | undefined;
    /** Fetches ahead the page of a kind of container, of Today, or of the workspace. */
    onWarm?: ((page: NavPage) => void) | undefined;
  }

  let {
    workspace,
    ownSpace,
    beside,
    todayHub,
    myWork,
    graph,
    routines,
    goals,
    catalog,
    secretNav,
    onSecretNavOpened,
    reader,
    library,
    onWarm,
  }: Props = $props();

  const hubShown = $derived(Boolean(todayHub && workspace.me?.id));
  const graphShown = $derived(Boolean(graph && !ownSpace && workspace.me?.id));
  const myWorkShown = $derived(Boolean(myWork && workspace.me?.id));
  const routinesShown = $derived(Boolean(routines && workspace.me?.id && !isGuest(workspace)));
  const readerShown = $derived(Boolean(reader && !ownSpace && workspace.me?.id));
  const libraryShown = $derived(Boolean(library && workspace.me?.id && !isGuest(workspace)));
</script>

{#snippet hub()}
  {#if todayHub}
    <SidebarNavButton
      testId="open-today-hub"
      active={todayHub.active}
      label={m.today_hub_title()}
      onclick={todayHub.onOpen}
      onWarm={() => onWarm?.('today')}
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
      onWarm={() => onWarm?.('graph')}
      icon={WaypointsIcon}
    />
  {/if}
{/snippet}
{#snippet myWorkButton()}
  {#if myWork}
    <SidebarNavButton
      testId="open-my-work"
      active={myWork.active}
      label={m.my_work_title()}
      onclick={myWork.onOpen}
      onWarm={() => onWarm?.('my-work')}
      icon={ListChecksIcon}
    />
  {/if}
{/snippet}
{#snippet routinesButton()}
  {#if routines}
    <SidebarNavButton
      testId="open-routines"
      active={routines.active}
      label={m.shell_routines()}
      onclick={routines.onOpen}
      onWarm={() => onWarm?.('routines')}
      icon={SproutIcon}
    />
  {/if}
{/snippet}
{#snippet libraryButton()}
  {#if library}
    <SidebarNavButton
      testId="open-library"
      active={library.active}
      label={m.shell_library()}
      onclick={library.onOpen}
      onWarm={() => onWarm?.('library')}
      icon={BookOpenIcon}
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
{#if !beside && myWorkShown && routinesShown}
  <div class="grid shrink-0 grid-cols-2 gap-1 px-2 pb-1">
    {@render myWorkButton()}
    {@render routinesButton()}
  </div>
{:else}
  {#if myWorkShown}<div class="shrink-0 px-2 pb-1">{@render myWorkButton()}</div>{/if}
  {#if routinesShown}<div class="shrink-0 px-2 pb-1">{@render routinesButton()}</div>{/if}
{/if}
{#if goals && workspace.me?.id && !isGuest(workspace)}
  <div class="shrink-0 px-2 pb-1">
    <SidebarNavButton
      testId="open-goals"
      active={goals.active}
      label={m.shell_goals()}
      onclick={goals.onOpen}
      onWarm={() => onWarm?.('goals')}
      icon={TargetIcon}
    />
  </div>
{/if}
{#if catalog && workspace.me?.id && !isGuest(workspace)}
  <div class="shrink-0 px-2 pb-1">
    <SidebarNavButton
      testId="open-catalog"
      active={catalog.active}
      label={m.shell_catalog()}
      onclick={catalog.onOpen}
      icon={BookHeartIcon}
    />
  </div>
{/if}
{#if secretNav && !ownSpace && workspace.me?.id}
  <div class="shrink-0 px-2 pb-1">
    {@render secretNav(() => onSecretNavOpened?.())}
  </div>
{/if}
{#if reader && readerShown}
  <div class="shrink-0 px-2 pb-1">
    <SidebarNavButton
      testId="open-reader"
      active={reader.active}
      label={m.shell_reader()}
      onclick={reader.onOpen}
      onWarm={() => onWarm?.('reader')}
      icon={BookOpenTextIcon}
    />
  </div>
{/if}
{#if libraryShown}<div class="shrink-0 px-2 pb-1">{@render libraryButton()}</div>{/if}
