<!--
  The dialog that goes over the drafts asked for in the panel of the AI assistant (`AiAssist`),
  action items or flashcards, fetched as it is first opened. Each ask is a dialog of its own.
-->
<script lang="ts">
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import type { Assistant } from '$lib/state/assistant.ts';

  import { actionItemsDialogChunk, flashcardDraftsDialogChunk } from './ai-chunks.ts';
  import type { AiDraftAsk, AiDraftPlaces } from './draft-rows.svelte.ts';

  interface Props {
    open: boolean;
    of: 'actions' | 'flashcards';
    assistant: Assistant;
    workspaceId: string;
    ask: AiDraftAsk;
    places: AiDraftPlaces;
  }

  let { open = $bindable(), of, ...props }: Props = $props();
</script>

{#if of === 'actions'}
  <LazyDialog chunk={actionItemsDialogChunk} bind:open>
    {#snippet children(ActionItemsDialog)}
      <ActionItemsDialog bind:open {...props} />
    {/snippet}
  </LazyDialog>
{:else}
  <LazyDialog chunk={flashcardDraftsDialogChunk} bind:open>
    {#snippet children(FlashcardDraftsDialog)}
      <FlashcardDraftsDialog bind:open {...props} />
    {/snippet}
  </LazyDialog>
{/if}
