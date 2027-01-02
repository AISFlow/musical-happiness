<!--
  The head of the sidebar (`Sidebar.svelte`): the brand, the button that closes it, and the
  search of the workspace (`onOpenSearch`): beside the board a bar that names its keys, in a
  drawer a button beside the one that closes it. As a drawer (a phone), it also names the
  space the reader is in: the top bar there keeps its room for the title, and names no
  shared space.
-->
<script lang="ts">
  import LockIcon from '@lucide/svelte/icons/lock';
  import PanelLeftCloseIcon from '@lucide/svelte/icons/panel-left-close';
  import SearchIcon from '@lucide/svelte/icons/search';
  import XIcon from '@lucide/svelte/icons/x';

  import BrandMark from '$lib/components/brand/BrandMark.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { shortcutKeys, shortcutLabel } from '$lib/keys.ts';

  interface Props {
    beside: boolean;
    /** The name of the space; undefined while there is none to name. */
    space: string | undefined;
    ownSpace: boolean;
    onClose: () => void;
    onOpenSearch: ((from: HTMLElement) => void) | undefined;
    onWarmSearch: (() => void) | undefined;
  }

  let { beside, space, ownSpace, onClose, onOpenSearch, onWarmSearch }: Props = $props();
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
  {#if onOpenSearch && !beside}
    <IconButton
      label={m.search_open()}
      data-testid="sidebar-open-search"
      aria-haspopup="dialog"
      aria-keyshortcuts={shortcutKeys('K')}
      onclick={(event: MouseEvent & { currentTarget: HTMLButtonElement }) => {
        onOpenSearch(event.currentTarget);
      }}
      onpointerenter={onWarmSearch}
      onfocusin={onWarmSearch}
    >
      <SearchIcon />
    </IconButton>
  {/if}
  <IconButton
    label={beside ? m.shell_collapse_sidebar() : m.shell_close_sidebar()}
    data-testid="close-sidebar"
    onclick={onClose}
  >
    {#if beside}<PanelLeftCloseIcon />{:else}<XIcon />{/if}
  </IconButton>
</div>
{#if !beside && space !== undefined}
  <p
    class="flex min-w-0 shrink-0 items-center gap-1.5 px-4 pb-1 text-sm text-muted-foreground"
    data-testid="sidebar-space"
  >
    {#if ownSpace}<LockIcon class="size-4 shrink-0" aria-hidden="true" />{/if}
    <span class="min-w-0 truncate" title={space}>{space}</span>
  </p>
{/if}

{#if onOpenSearch && beside}
  <div class="shrink-0 px-2 py-1">
    <button
      type="button"
      data-testid="sidebar-open-search"
      aria-haspopup="dialog"
      aria-keyshortcuts={shortcutKeys('K')}
      class="flex min-h-9 w-full items-center gap-2 rounded-lg border border-input-border bg-background px-2.5 text-left text-muted-foreground hover:bg-sidebar-accent roomy:min-h-touch"
      onclick={(event) => {
        onOpenSearch(event.currentTarget);
      }}
      onpointerenter={onWarmSearch}
      onfocus={onWarmSearch}
    >
      <SearchIcon class="size-4 shrink-0" aria-hidden="true" />
      <span class="min-w-0 flex-1 truncate">{m.search_open()}</span>
      <kbd class="font-sans text-xs" aria-hidden="true">{shortcutLabel('K')}</kbd>
    </button>
  </div>
{/if}
