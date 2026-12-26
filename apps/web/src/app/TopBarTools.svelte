<!--
  App-supplied top-bar tools rendered inside `AppShell`'s `search` slot:
  active personal timer pill, workspace search, notification bell, and desktop
  keyboard shortcuts trigger (with idempotent intent prefetch on hover/focus),
  which gives its room to the title where a finger needs larger buttons.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const timeHostChunk = new LazyChunk(() => import('./TimeHost.svelte'));
</script>

<script lang="ts">
  import KeyboardIcon from '@lucide/svelte/icons/keyboard';
  import { tick, type Snippet } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { shortcutsDialogBodyChunk } from '$lib/features/shell/dialog-chunks.ts';
  import { shortcutsKeysLabel, shortcutsKeysNames } from '$lib/features/shell/shortcuts-keys.ts';
  import { focusAdrift, focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { pane } from '$lib/layout/room.svelte.ts';
  import type { WorkspaceInfo } from '$lib/state/backend.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import LazyView from './LazyView.svelte';
  import NotificationsHost from './NotificationsHost.svelte';
  import type { Router } from './router.svelte.ts';
  import WorkspaceAiHost from './WorkspaceAiHost.svelte';
  import WorkspaceSearch from './WorkspaceSearch.svelte';

  interface Props {
    workspace: Workspace;
    router: Router;
    openWorkspaces: readonly (WorkspaceInfo & { href: string })[];
    onOpenLinked: () => void;
    onSso: (orgId: string) => Promise<void>;
    onOpenShortcuts?: (() => void) | undefined;
    /** Optional chunk override for intent-prefetch tests. */
    shortcutsChunk?: Pick<LazyChunk<unknown>, 'load'> | undefined;
    /** The bar's last buttons (undo, redo, a narrow pane's `bar-menu`), before a timer in a row of its own. */
    trailing?: Snippet | undefined;
  }

  let {
    workspace,
    router,
    openWorkspaces,
    onOpenLinked,
    onSso,
    onOpenShortcuts,
    shortcutsChunk = shortcutsDialogBodyChunk,
    trailing,
  }: Props = $props();

  /** The timer has a row of its own under the bar's (`ActiveTimerPill` wraps at the same width). */
  const timerBelow = $derived(pane.measured && !pane.expanded);
  /** The running timer as `TimeHost` draws it, once that has loaded. */
  let timerPill = $state.raw<Snippet>();

  /**
   * The timer is drawn anew where it moves to, and the focus on its link or its stop button
   * goes with the old one: read before that, and put on the same control of the new one.
   */
  let drawnBelow: boolean | undefined;
  $effect.pre(() => {
    if (drawnBelow === timerBelow) return;
    drawnBelow = timerBelow;
    const control = document.activeElement?.getAttribute('data-testid');
    if (control !== 'active-timer-link' && control !== 'active-timer-stop') return;
    void tick().then(() => {
      const moved = document.querySelector<HTMLElement>(`[data-testid="${control}"]`);
      if (focusAdrift(moved)) focusRevealed(moved, { preventScroll: true });
    });
  });

  const keys = shortcutsKeysLabel();
  let aiHost = $state<{ openAi: (seedQuery?: string, from?: HTMLElement) => boolean }>();
  const canShowShortcuts = $derived(
    onOpenShortcuts !== undefined && workspace.entered === 'ready' && workspace.info !== undefined,
  );

  function askWorkspaceAi(query?: string): void {
    aiHost?.openAi(query);
  }

  function warmShortcuts(): void {
    if (!canShowShortcuts) return;
    shortcutsChunk.load();
  }
</script>

{#if !timerBelow}
  {@render timerPill?.()}
{/if}
<WorkspaceSearch {workspace} {router} onAskAi={askWorkspaceAi} />
<WorkspaceAiHost bind:this={aiHost} {workspace} {router} />
<NotificationsHost {workspace} {router} />
{#if canShowShortcuts}
  <IconButton
    label={m.shell_shortcuts()}
    title={m.shell_shortcuts_keys({ keys })}
    data-testid="open-shortcuts"
    aria-haspopup="dialog"
    aria-keyshortcuts={shortcutsKeysNames()}
    class="@max-view-row/pane:hidden roomy:@max-header/pane:hidden"
    onpointerenter={warmShortcuts}
    onfocusin={warmShortcuts}
    onclick={() => onOpenShortcuts?.()}
  >
    <KeyboardIcon aria-hidden="true" />
  </IconButton>
{/if}
{@render trailing?.()}
{#if timerBelow}
  {@render timerPill?.()}
{/if}
{#if workspace.backend.time}
  <LazyView chunk={timeHostChunk} quiet>
    {#snippet children(TimeHost)}
      <TimeHost
        {workspace}
        {router}
        {openWorkspaces}
        {onOpenLinked}
        {onSso}
        onPill={(pill: Snippet | undefined) => {
          timerPill = pill;
        }}
      />
    {/snippet}
  </LazyView>
{/if}
