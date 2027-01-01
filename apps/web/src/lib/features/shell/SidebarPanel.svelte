<!--
  Where the list of the sidebar stands (`shellLayout`): a column beside the page, or over it,
  out of sight until it slides in as a drawer, with the page dimmed under it.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { shellCovered } from '$lib/layout/over-pane.svelte.ts';
  import { paneWidths } from '$lib/layout/pane-widths.svelte.ts';

  import type { ShellLayout } from './layout.ts';

  interface Props {
    list: ShellLayout['list'];
    drawerOut: boolean;
    panel: HTMLElement | null;
    onCloseDrawer: () => void;
    children: Snippet;
  }

  let { list, drawerOut, panel = $bindable(), onCloseDrawer, children }: Props = $props();
</script>

{#if drawerOut}
  <button
    type="button"
    tabindex="-1"
    data-testid="sidebar-scrim"
    data-print-hide
    aria-label={m.shell_close_sidebar()}
    class="fixed inset-0 z-40 animate-in cursor-default scrim duration-200 fade-in-0"
    onclick={onCloseDrawer}
  ></button>
{/if}

<div
  bind:this={panel}
  data-testid="sidebar"
  data-print-hide
  role={drawerOut ? 'dialog' : undefined}
  aria-modal={drawerOut ? 'true' : undefined}
  aria-label={m.ui_sidebar_title()}
  tabindex="-1"
  inert={(list === 'over' && !drawerOut) || shellCovered()}
  style:width={list === 'beside' ? `${paneWidths.sidebar}px` : undefined}
  class={[
    'flex flex-col bg-sidebar text-sidebar-foreground outline-none',
    list === 'beside'
      ? 'shrink-0 border-r'
      : 'fixed inset-y-0 left-0 z-40 w-[calc(min(18rem,75vw)+var(--safe-left))] border-r pt-(--safe-top) pl-(--safe-left) shadow-lg',
    list === 'over' &&
      (drawerOut
        ? '[transition:translate_200ms_ease-out]'
        : 'invisible -translate-x-full [transition:translate_200ms_ease-in,visibility_0s_200ms]'),
  ]}
>
  {@render children()}
</div>
