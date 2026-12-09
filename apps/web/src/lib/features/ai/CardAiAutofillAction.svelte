<!--
  Lightweight host & lazy dialog boundary for Board DB AI Property Autofill.
  Mounted once per board inside `BoardPage.svelte` (attaching to the board's
  `BoardAutofillOpener` context) so both `CardProperties.svelte` and
  `BulkBar.svelte` share one availability check and one strictly lazy
  `BoardAiAutofillDialog.svelte` chunk.
-->
<script lang="ts">
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { offersAssistant } from '$lib/state/assistant.ts';
  import {
    autofillableProperties,
    type BoardAutofillHost,
    type BoardAutofillOpener,
  } from '$lib/state/board-autofill.svelte.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';

  import { AiAvailabilityHolder } from './ai-availability.svelte.ts';
  import { boardAiAutofillDialogChunk } from './ai-chunks.ts';

  interface Props {
    board: BoardStore;
    opener: BoardAutofillOpener;
  }

  let { board, opener }: Props = $props();

  const workspace = $derived(board.workspace);
  const workspaceId = $derived(workspace.info?.id);
  const assistant = $derived(workspace.backend.assistant);
  const eligible = $derived(
    board.canEdit &&
      !board.board?.isTemplate &&
      offersAssistant(workspace.info) &&
      assistant?.autofillBoard !== undefined &&
      autofillableProperties(board.board?.cardProperties ?? []).length > 0,
  );

  const availability = $derived(new AiAvailabilityHolder(assistant, workspaceId, eligible));
  // Each holder is let go once another replaces it, and when the board goes.
  $effect(() => {
    const current = availability;
    return () => {
      current.dispose();
    };
  });

  const host: BoardAutofillHost = {
    get available() {
      return eligible && availability.state === 'available';
    },
    warm() {
      boardAiAutofillDialogChunk.load();
    },
  };

  $effect(() => opener.attach(host));
</script>

{#if opener.open && opener.cardIds.length > 0}
  <LazyDialog chunk={boardAiAutofillDialogChunk} bind:open={opener.open}>
    {#snippet children(BoardAiAutofillDialog)}
      <BoardAiAutofillDialog
        bind:open={opener.open}
        {board}
        cardIds={opener.cardIds}
        initialPropertyId={opener.propertyId}
      />
    {/snippet}
  </LazyDialog>
{/if}
