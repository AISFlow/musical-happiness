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
  import type { AnswerSource } from '$lib/features/ai/briefing-page.ts';
  import { Opener } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { opensWorkspaceAi, workspaceAiKeysLabel, workspaceAiKeysNames } from '$lib/keys.ts';
  import { overlayOpen } from '$lib/layout/back.svelte.ts';
  import { offersAssistant, type WorkspaceAiCitation } from '$lib/state/assistant.ts';
  import { leavePaperJump } from '$lib/state/paper-jump.svelte.ts';
  import type { WikiPage } from '$lib/state/wiki-types.ts';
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

  function hrefOf(source: AnswerSource): string {
    if (source.of === 'document') return router.href(routeOfPlace(router, placeOf(source)));
    return router.href({ kind: 'library', workspaceId: workspace.info?.id });
  }

  async function goTo(place: Place): Promise<void> {
    open = false;
    await tick();
    goToPlace(router, place);
    await tick();
    focusThePlace();
  }

  async function jump(source: AnswerSource): Promise<void> {
    if (source.of === 'document') {
      await goTo(placeOf(source));
      return;
    }
    const workspaceId = workspace.info?.id;
    if (!workspaceId) return;
    const { ownerId, libraryId, itemKey } = source;
    open = false;
    await tick();
    // Taken by the library that is shown already, as by one that comes.
    leavePaperJump({ workspaceId, ref: { kind: 'item', ownerId, libraryId, itemKey }, page: 1 });
    router.go({ kind: 'library', workspaceId });
  }

  function placeOfPage({ id, wikiId }: WikiPage): Place {
    const workspaceId = workspace.info?.id;
    return { kind: 'page', id, containerId: wikiId, containerKind: 'wiki', workspaceId };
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
          onJump={(source: AnswerSource) => void jump(source)}
          onSaved={(page: WikiPage) => void goTo(placeOfPage(page))}
          {returnTo}
        />
      {/snippet}
    </LazyDialog>
  {/if}
{/if}
