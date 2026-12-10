<!--
  Header bar of a synced block (`SyncedBlockView.svelte`):
  - `"N곳에서 동기화 중"` location switcher: a disclosure of the caller-readable
    usages, a list of links of buttons; Escape closes it and gives the focus back
  - `"동기화 링크 복사"` clipboard button with accessible status notice
  - `"동기화 해제"` detach button (when the host editor is editable)
  - `"삭제"` delete button (for whoever edits its source, in an editable host),
    which asks first
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';
  import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
  import Link2Icon from '@lucide/svelte/icons/link-2';
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import UnlinkIcon from '@lucide/svelte/icons/unlink';
  import { on } from 'svelte/events';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { SyncedBlockUsage } from '$lib/state/synced-block-types.ts';

  interface Props {
    usages: readonly SyncedBlockUsage[];
    canEdit: boolean;
    canDetach: boolean;
    saving: boolean;
    savedNotice: boolean;
    copyNotice: '' | 'copied' | 'failed';
    onOpenUsage: (usage: SyncedBlockUsage) => void;
    /** The list of usages is opened: what it shows may be read again. */
    onShowUsages?: (() => void) | undefined;
    onCopyLink: () => void;
    onDetach: () => void;
    /** Asks to delete the synced block; drawn only where it is given. */
    onDelete?: (() => void) | undefined;
  }

  let {
    usages,
    canEdit,
    canDetach,
    saving,
    savedNotice,
    copyNotice,
    onOpenUsage,
    onShowUsages,
    onCopyLink,
    onDetach,
    onDelete,
  }: Props = $props();

  let locationsOpen = $state(false);
  let headerEl = $state<HTMLElement | undefined>(undefined);
  let triggerEl = $state<HTMLButtonElement | undefined>(undefined);
  const listId = $props.id();

  $effect(() => {
    if (!locationsOpen) return;
    return on(document, 'pointerdown', (event) => {
      const target = event.target;
      if (headerEl && target instanceof Node && !headerEl.contains(target)) {
        locationsOpen = false;
      }
    });
  });

  /** Escape closes the list where it is pressed, and nothing around it (a dialog). */
  function onKeydown(event: KeyboardEvent): void {
    if (event.key !== 'Escape' || !locationsOpen) return;
    event.stopPropagation();
    locationsOpen = false;
    triggerEl?.focus();
  }

  function kindLabel(usage: SyncedBlockUsage): string {
    switch (usage.containerKind) {
      case 'wiki':
        return m.graph_kind_page();
      case 'board':
        return m.graph_kind_card();
      case 'course':
        return m.graph_kind_unit();
      default:
        return usage.containerKind;
    }
  }
</script>

<header class="synced-bar" bind:this={headerEl}>
  <div class="usage-wrap" {@attach (wrap: HTMLElement) => on(wrap, 'keydown', onKeydown)}>
    <button
      type="button"
      class="usage-trigger"
      aria-expanded={locationsOpen}
      aria-controls={listId}
      bind:this={triggerEl}
      data-testid="synced-block-usages-toggle"
      onclick={() => {
        locationsOpen = !locationsOpen;
        if (locationsOpen) onShowUsages?.();
      }}
    >
      <RefreshCwIcon class="icon-sm" aria-hidden="true" />
      <span>
        {usages.length === 1
          ? m.synced_block_usage_count_one()
          : m.synced_block_usage_count_other({ count: usages.length })}
      </span>
      <ChevronDownIcon class="icon-xs" aria-hidden="true" />
    </button>

    {#if locationsOpen}
      <div
        id={listId}
        class="usage-menu"
        role="group"
        aria-label={m.synced_block_usages_label()}
        data-testid="synced-block-usages-menu"
      >
        {#if usages.length === 0}
          <p class="usage-empty">{m.synced_block_usages_empty()}</p>
        {:else}
          <ul class="usage-list">
            {#each usages as usage (usage.blockId)}
              <li>
                <button
                  type="button"
                  class="usage-item"
                  data-testid="synced-block-usage-item"
                  data-usage-block-id={usage.blockId}
                  onclick={() => {
                    locationsOpen = false;
                    onOpenUsage(usage);
                  }}
                >
                  <span class="usage-title">
                    {usage.blockTitle || m.editor_reference_untitled()}
                  </span>
                  <span class="usage-meta">
                    {usage.containerTitle} · {kindLabel(usage)}
                  </span>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    {/if}
  </div>

  <div class="bar-actions">
    {#if saving}
      <span class="sync-state" role="status">{m.synced_block_saving()}</span>
    {:else if savedNotice}
      <span class="sync-state" role="status">{m.synced_block_saved()}</span>
    {:else if !canEdit}
      <span class="sync-state">{m.synced_block_readonly()}</span>
    {/if}

    <button
      type="button"
      class="action-btn"
      data-testid="synced-block-copy-link"
      onclick={onCopyLink}
    >
      {#if copyNotice === 'copied'}
        <CheckIcon class="icon-xs" aria-hidden="true" />
      {:else}
        <Link2Icon class="icon-xs" aria-hidden="true" />
      {/if}
      <span>{m.synced_block_copy_link()}</span>
    </button>

    {#if canDetach}
      <button type="button" class="action-btn" data-testid="synced-block-detach" onclick={onDetach}>
        <UnlinkIcon class="icon-xs" aria-hidden="true" />
        <span>{m.synced_block_detach()}</span>
      </button>
    {/if}

    {#if onDelete}
      <button type="button" class="action-btn" data-testid="synced-block-delete" onclick={onDelete}>
        <Trash2Icon class="icon-xs" aria-hidden="true" />
        <span>{m.synced_block_delete()}</span>
      </button>
    {/if}
  </div>
</header>

<style>
  .synced-bar {
    position: relative;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.375rem 0.5rem;
    margin-block-end: 0.5rem;
    padding-block-end: 0.375rem;
    border-block-end: 1px solid var(--border);
    font-size: 0.8125rem;
    color: var(--muted-foreground);
  }
  .usage-wrap {
    position: relative;
    min-width: 0;
  }
  .usage-trigger,
  .action-btn {
    display: inline-flex;
    align-items: center;
    gap: 0.3125rem;
    min-height: 1.875rem;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    padding: 0 0.5rem;
    font-size: 0.8125rem;
    font-weight: 500;
    color: var(--foreground);
    background: transparent;
    cursor: pointer;
  }
  .usage-trigger {
    color: var(--primary);
  }
  .action-btn {
    border-color: var(--border);
    color: var(--muted-foreground);
  }
  .usage-trigger:hover,
  .action-btn:hover {
    background: var(--muted);
    color: var(--foreground);
  }
  .usage-trigger:focus-visible,
  .action-btn:focus-visible,
  .usage-item:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .bar-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.375rem;
  }
  .sync-state {
    font-size: 0.75rem;
    color: var(--muted-foreground);
    padding-inline: 0.25rem;
  }
  .usage-menu {
    position: absolute;
    inset-block-start: calc(100% + 0.25rem);
    inset-inline-start: 0;
    z-index: 30;
    width: min(20rem, calc(100vw - 3rem));
    max-height: 16rem;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--popover);
    color: var(--popover-foreground);
    padding: 0.25rem;
    box-shadow: 0 6px 18px color-mix(in oklch, var(--foreground) 12%, transparent);
  }
  .usage-list {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .usage-item {
    display: flex;
    width: 100%;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.125rem;
    border: 0;
    border-radius: var(--radius-md);
    padding: 0.4375rem 0.625rem;
    background: transparent;
    color: var(--popover-foreground);
    text-align: start;
    cursor: pointer;
  }
  .usage-item:hover {
    background: var(--muted);
  }
  .usage-title {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 0.875rem;
    font-weight: 500;
  }
  .usage-meta {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .usage-empty {
    margin: 0;
    padding: 0.5rem 0.625rem;
    font-size: 0.8125rem;
    color: var(--muted-foreground);
  }
  :global(.synced-bar .icon-sm) {
    width: 0.9375rem;
    height: 0.9375rem;
    flex: none;
  }
  :global(.synced-bar .icon-xs) {
    width: 0.8125rem;
    height: 0.8125rem;
    flex: none;
  }
  @media (pointer: coarse) {
    .usage-trigger,
    .action-btn {
      min-height: 2.75rem;
    }
  }
</style>
