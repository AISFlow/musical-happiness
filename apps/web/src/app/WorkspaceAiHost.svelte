<!--
  Top-bar workspace AI Q&A trigger + global ⌘J / Ctrl+J listener + strictly lazy
  `WorkspaceAiDialog.svelte` boundary. Mounted inside `TopBarTools.svelte` only
  for non-personal workspaces where the user is not a guest.
-->
<script lang="ts">
  import SparklesIcon from '@lucide/svelte/icons/sparkles';
  import { tick } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { workspaceAiDialogChunk } from '$lib/features/ai/ai-chunks.ts';
  import {
    opensWorkspaceAi,
    workspaceAiKeysLabel,
    workspaceAiKeysNames,
  } from '$lib/features/ai/ai-keys.ts';
  import { Opener } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { overlayOpen } from '$lib/layout/back.svelte.ts';
  import { offersAssistant, type WorkspaceAiCitation } from '$lib/state/assistant.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { focusThePlace, goToPlace, routeOfPlace, type Place } from './places.ts';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
  }

  let { workspace, router }: Props = $props();

  let open = $state(false);
  let initialQuestion = $state('');
  let dialog = $state<{ focusField: () => void }>();
  const opener = new Opener();

  const keys = workspaceAiKeysLabel();
  const offered = $derived(
    workspace.entered === 'ready' &&
      offersAssistant(workspace.info) &&
      workspace.backend.assistant?.askWorkspace !== undefined,
  );

  function otherOverlayOpen(): boolean {
    const other = '[aria-modal="true"]:not([data-card-dialog], [data-state="closed"])';
    return overlayOpen() || document.querySelector(other) !== null;
  }

  export function openAi(seedQuery?: string, from?: HTMLElement): boolean {
    if (!offered || (!open && otherOverlayOpen())) return false;
    const focused = document.activeElement;
    const kept = focused instanceof HTMLElement && !focused.closest('[data-workspace-ai-dialog]');
    opener.hold(from ?? (kept ? focused : undefined));
    initialQuestion = seedQuery?.trim() ?? '';
    open = true;
    return true;
  }

  function onkeydown(event: KeyboardEvent): void {
    if (!offered || !opensWorkspaceAi(event)) return;
    if (open) {
      event.preventDefault();
      if (!event.repeat) dialog?.focusField();
      return;
    }
    if (!event.repeat && openAi()) event.preventDefault();
  }

  function returnTo(): HTMLElement | undefined {
    return opener.take() ?? document.querySelector('main') ?? undefined;
  }

  function placeOf(citation: WorkspaceAiCitation): Place {
    const kind =
      citation.containerKind === 'board'
        ? 'card'
        : citation.containerKind === 'wiki'
          ? 'page'
          : 'unit';
    return {
      kind,
      id: citation.blockId,
      containerId: citation.containerId,
      containerKind: citation.containerKind,
      workspaceId: workspace.info?.id,
    };
  }

  function hrefOf(citation: WorkspaceAiCitation): string {
    return router.href(routeOfPlace(router, placeOf(citation)));
  }

  async function jump(citation: WorkspaceAiCitation): Promise<void> {
    const target = placeOf(citation);
    open = false;
    await tick();
    goToPlace(router, target);
    await tick();
    focusThePlace();
  }

  function warm(): void {
    if (!offered) return;
    workspaceAiDialogChunk.load();
  }
</script>

<svelte:window {onkeydown} />

{#if offered}
  <IconButton
    label={m.ai_qa_open()}
    title={m.ai_qa_open_keys({ keys })}
    data-testid="open-workspace-ai"
    aria-haspopup="dialog"
    aria-keyshortcuts={workspaceAiKeysNames()}
    onpointerenter={warm}
    onfocusin={warm}
    onclick={(event: MouseEvent & { currentTarget: HTMLButtonElement }) => {
      openAi(undefined, event.currentTarget);
    }}
  >
    <SparklesIcon />
  </IconButton>

  {#if open}
    <LazyDialog chunk={workspaceAiDialogChunk} bind:open>
      {#snippet children(WorkspaceAiDialog)}
        <WorkspaceAiDialog
          bind:open
          bind:this={dialog}
          {workspace}
          {initialQuestion}
          {hrefOf}
          onJump={(citation: WorkspaceAiCitation) => void jump(citation)}
          {returnTo}
        />
      {/snippet}
    </LazyDialog>
  {/if}
{/if}
