<!--
  Interactive 1-click `/button` (`/버튼`) Action Block (`action-button.ts`,
  `ActionButtonHost.svelte`).

  Clicking executes 1..=5 ordered declarative steps with a double-submit lock
  and accessible status/error feedback (`role="status"` / `role="alert"`).
  Editors can open `ActionButtonConfigPopover.svelte` to customize the label,
  icon, and action pipeline.
-->
<script lang="ts">
  import ArrowUpRightIcon from '@lucide/svelte/icons/arrow-up-right';
  import BookmarkIcon from '@lucide/svelte/icons/bookmark';
  import CalendarIcon from '@lucide/svelte/icons/calendar';
  import FilePlusIcon from '@lucide/svelte/icons/file-plus';
  import LoaderCircleIcon from '@lucide/svelte/icons/loader-circle';
  import PlayIcon from '@lucide/svelte/icons/play';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import Settings2Icon from '@lucide/svelte/icons/settings-2';
  import SparklesIcon from '@lucide/svelte/icons/sparkles';
  import SquareCheckIcon from '@lucide/svelte/icons/square-check';
  import SquarePlusIcon from '@lucide/svelte/icons/square-plus';
  import ZapIcon from '@lucide/svelte/icons/zap';
  import { onDestroy } from 'svelte';

  import type {
    ActionButtonConfig,
    ActionButtonNodeContext,
  } from '$lib/editor/action-button-read.ts';
  import type { ActionButtonIcon } from '$lib/editor/action-button-schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { Router } from '../router.svelte.ts';
  import ActionButtonConfigPopover from './ActionButtonConfigPopover.svelte';
  import { actionDestinations, executeActionButton } from './action-button-run.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
    config: ActionButtonConfig;
    nodeContext: ActionButtonNodeContext;
  }

  let { workspace, router, config, nodeContext }: Props = $props();

  let running = $state(false);
  let configuring = $state(false);
  let configureButton = $state<HTMLButtonElement | undefined>(undefined);
  let statusText = $state('');
  let errorText = $state('');
  let clearTimer: ReturnType<typeof setTimeout> | undefined;
  /** Where the steps act, said before the click: the board a card is made in, what opens. */
  const destinations = $derived(actionDestinations(config, workspace.containers));
  const destinationsId = $props.id();

  onDestroy(() => {
    clearTimeout(clearTimer);
  });

  async function run(): Promise<void> {
    if (running) return;
    running = true;
    statusText = '';
    errorText = '';
    clearTimeout(clearTimer);
    try {
      const outcome = await executeActionButton(config, workspace, router, nodeContext);
      if (outcome.ok) {
        statusText = m.action_button_done();
        clearTimer = setTimeout(() => {
          statusText = '';
        }, 4000);
      } else {
        errorText = outcome.message;
      }
    } finally {
      running = false;
    }
  }

  function handleSave(next: {
    label: string;
    icon?: ActionButtonIcon | undefined;
    actionsJson: string;
  }): void {
    configuring = false;
    nodeContext.updateConfig?.(next);
  }

  function handleDelete(): void {
    configuring = false;
    nodeContext.removeNode?.();
  }
</script>

<div class="action-block" data-testid="action-button-block">
  <div class="action-row">
    <button
      type="button"
      class="run-btn"
      disabled={running}
      aria-busy={running}
      aria-describedby={destinations.length > 0 ? destinationsId : undefined}
      data-testid="action-button-run"
      onclick={() => {
        void run();
      }}
    >
      {#if running}
        <LoaderCircleIcon class="icon-sm spin" aria-hidden="true" />
      {:else if config.icon === 'play'}
        <PlayIcon class="icon-sm" aria-hidden="true" />
      {:else if config.icon === 'sparkles'}
        <SparklesIcon class="icon-sm" aria-hidden="true" />
      {:else if config.icon === 'file-plus'}
        <FilePlusIcon class="icon-sm" aria-hidden="true" />
      {:else if config.icon === 'square-plus'}
        <SquarePlusIcon class="icon-sm" aria-hidden="true" />
      {:else if config.icon === 'arrow-up-right'}
        <ArrowUpRightIcon class="icon-sm" aria-hidden="true" />
      {:else if config.icon === 'check-square'}
        <SquareCheckIcon class="icon-sm" aria-hidden="true" />
      {:else if config.icon === 'zap'}
        <ZapIcon class="icon-sm" aria-hidden="true" />
      {:else if config.icon === 'calendar'}
        <CalendarIcon class="icon-sm" aria-hidden="true" />
      {:else if config.icon === 'bookmark'}
        <BookmarkIcon class="icon-sm" aria-hidden="true" />
      {:else}
        <PlusIcon class="icon-sm" aria-hidden="true" />
      {/if}
      <span class="run-label">{running ? m.action_button_running() : config.label}</span>
    </button>

    {#if nodeContext.editable && nodeContext.updateConfig}
      <button
        type="button"
        class="cfg-btn"
        aria-label={m.action_button_configure()}
        aria-expanded={configuring}
        bind:this={configureButton}
        data-testid="action-button-configure"
        onclick={() => {
          configuring = !configuring;
        }}
      >
        <Settings2Icon class="icon-sm" aria-hidden="true" />
      </button>
    {/if}

    {#if statusText}
      <span class="feedback ok" role="status" data-testid="action-button-status">
        {statusText}
      </span>
    {/if}

    {#if errorText}
      <span class="feedback err" role="alert" data-testid="action-button-error">
        {errorText}
      </span>
    {/if}
  </div>

  {#if destinations.length > 0}
    <p class="destinations" id={destinationsId} data-testid="action-button-destinations">
      {destinations.join(' · ')}
    </p>
  {/if}

  {#if configuring}
    <ActionButtonConfigPopover
      {workspace}
      {config}
      onSave={handleSave}
      onDelete={nodeContext.removeNode ? handleDelete : undefined}
      onClose={() => {
        configuring = false;
        configureButton?.focus();
      }}
    />
  {/if}
</div>

<style>
  .action-block {
    margin-block: 0.25rem;
    word-break: keep-all;
  }
  .action-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.375rem;
  }
  .run-btn {
    display: inline-flex;
    align-items: center;
    gap: 0.4375rem;
    max-width: 100%;
    min-height: 2.125rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 0.3125rem 0.75rem;
    background: var(--secondary);
    color: var(--secondary-foreground);
    font-size: 0.875rem;
    font-weight: 500;
    cursor: pointer;
  }
  .run-btn:hover:not(:disabled) {
    background: var(--muted);
  }
  .run-btn:disabled {
    opacity: 0.65;
    cursor: wait;
  }
  .run-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .cfg-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 2rem;
    min-height: 2rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--background);
    color: var(--muted-foreground);
    cursor: pointer;
  }
  .cfg-btn:hover {
    background: var(--muted);
    color: var(--foreground);
  }
  .run-btn:focus-visible,
  .cfg-btn:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .destinations {
    margin-block: 0.1875rem 0;
    font-size: 0.75rem;
    color: var(--muted-foreground);
    overflow-wrap: anywhere;
  }
  .feedback {
    font-size: 0.8125rem;
    font-weight: 500;
  }
  .feedback.ok {
    color: var(--primary);
  }
  .feedback.err {
    color: var(--destructive);
  }
  :global(.action-block .icon-sm) {
    width: 0.9375rem;
    height: 0.9375rem;
    flex: none;
  }
  :global(.action-block .spin) {
    animation: action-button-spin 0.8s linear infinite;
  }
  @keyframes action-button-spin {
    to {
      transform: rotate(360deg);
    }
  }
  @media (pointer: coarse) {
    .run-btn,
    .cfg-btn {
      min-height: 2.75rem;
      min-width: 2.75rem;
    }
  }
</style>
