<!--
  The open card dialog over `BoardPage.svelte`, with its header actions: the
  personal timer, and the AI assistant where the organization has it (never
  on a shared link). The timer is fetched on first card open and kept mounted
  while the board stays open. A suggestion of the assistant is put at the end
  of the card's body through the body's editor, as the reader's own change.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const createFsrsCardChunk = new LazyChunk(
    () => import('$lib/features/fsrs/CreateFsrsCardDialog.svelte'),
  );
  const cardCitationsChunk = new LazyChunk(
    () => import('$lib/features/library/CardCitationsDialog.svelte'),
  );
  // The citations' previews, fetched apart, as the wiki's page fetches them.
  const citationPreviewsChunk = new LazyChunk(() => import('./CitationPreviews.svelte'));
</script>

<script lang="ts">
  import LayersIcon from '@lucide/svelte/icons/layers';
  import QuoteIcon from '@lucide/svelte/icons/quote';
  import type { Editor as TiptapEditor } from '@tiptap/core';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import AiAssist from '$lib/features/ai/AiAssist.svelte';
  import CardDialog from '$lib/features/card/CardDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardView } from '$lib/logic/wire.ts';
  import { offersAssistant } from '$lib/state/assistant.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import type { CardStore } from '$lib/state/card.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { BodyStudios } from './body-studios.ts';
  import BodyStudiosHost from './BodyStudiosHost.svelte';
  import { isSharedRoute, type Router } from './router.svelte.ts';
  import TimeTargetControl from './TimeTargetControl.svelte';

  interface Props {
    workspace: Workspace;
    board: BoardStore;
    view: BoardView;
    router: Router;
    cardId: string | undefined;
    cardHref: (cardId: string) => string;
    onOpenCard: (cardId: string, options?: { replace?: boolean }) => void;
  }

  let { workspace, board, view, router, cardId, cardHref, onOpenCard }: Props = $props();

  /** The editor of the open card's body, once its room's editor is made: not reactive on purpose. */
  let bodyEditor: { cardId: string; editor: TiptapEditor } | undefined;

  $effect(() => {
    if (workspace.backend.library) citationPreviewsChunk.load();
  });

  /** The studios the card body's `/` opens. */
  const studios = new BodyStudios();
  let flashcardOpen = $state(false);
  let flashcardCardId = $state<string | undefined>(undefined);
  let citationsOpen = $state(false);
  let citationsCardId = $state<string | undefined>(undefined);

  async function insertInto(cardId: string, markdown: string): Promise<boolean> {
    const held = bodyEditor;
    if (held?.cardId !== cardId) return false;
    // With the editor's code, not with the board's: only who takes a suggestion needs it.
    const { appendMarkdown } = await import('$lib/editor/append-markdown.ts');
    return appendMarkdown(held.editor, markdown);
  }
</script>

<CardDialog
  {board}
  {view}
  {cardHref}
  {cardId}
  {onOpenCard}
  onClose={() => {
    router.closeCard();
  }}
  onBodyEditor={(id: string, editor: TiptapEditor) => {
    bodyEditor = { cardId: id, editor };
    studios.adopt(id, editor);
  }}
  {...studios.slashFor(workspace.secretAccountingEnabled)}
>
  {#snippet headerActions(card: CardStore)}
    {#if !isSharedRoute(router.route) && workspace.backend.time && workspace.me?.id && !board.board?.isTemplate && card.summary && !card.summary.fields.isTemplate && !card.missing}
      <TimeTargetControl
        {workspace}
        workspaceId={board.board?.workspaceId}
        containerId={board.boardId}
        blockId={card.cardId}
        defaultKind="work"
      />
    {/if}
    {#if !isSharedRoute(router.route) && workspace.backend.fsrs && workspace.me?.id && !board.board?.isTemplate && card.summary && !card.summary.fields.isTemplate && !card.missing && board.board?.workspaceId}
      <IconButton
        label={m.card_flashcard_add()}
        data-testid="card-flashcard-add"
        onclick={() => {
          createFsrsCardChunk.ensure();
          flashcardCardId = card.cardId;
          flashcardOpen = true;
        }}
      >
        <LayersIcon class="size-4" />
      </IconButton>
    {/if}
    {#if !isSharedRoute(router.route) && workspace.backend.library && workspace.me?.id && !board.board?.isTemplate && card.summary && !card.summary.fields.isTemplate && !card.missing && board.board?.workspaceId}
      <IconButton
        label={m.card_citations_open()}
        data-testid="card-citations-open"
        onclick={() => {
          cardCitationsChunk.ensure();
          citationsCardId = card.cardId;
          citationsOpen = true;
        }}
      >
        <QuoteIcon class="size-4" />
      </IconButton>
    {/if}
    {@const assistant = workspace.backend.assistant}
    {@const workspaceId = board.board?.workspaceId}
    {#if assistant && workspaceId && offersAssistant(workspace.info) && !isSharedRoute(router.route) && workspace.me?.id && card.summary && !card.missing}
      {#key card.cardId}
        <AiAssist
          {assistant}
          {workspaceId}
          target={{ kind: 'card', boardId: board.boardId, cardId: card.cardId }}
          canEdit={board.canEdit}
          insert={(markdown: string) => insertInto(card.cardId, markdown)}
        />
      {/key}
    {/if}
  {/snippet}
</CardDialog>

<BodyStudiosHost {studios} secret={workspace.secretAccountingEnabled} />
{#if citationPreviewsChunk.value}
  <citationPreviewsChunk.value {workspace} {router} />
{/if}

{#if workspace.backend.fsrs && board.board?.workspaceId && flashcardCardId}
  {@const cardWorkspaceId = board.board.workspaceId}
  {@const targetCardId = flashcardCardId}
  <LazyDialog chunk={createFsrsCardChunk} bind:open={flashcardOpen}>
    {#snippet children(CreateFsrsCardDialog)}
      <CreateFsrsCardDialog
        bind:open={flashcardOpen}
        {workspace}
        workspaceId={cardWorkspaceId}
        deckContainerId={board.boardId}
        initialSource={{ kind: 'card', containerId: board.boardId, targetId: targetCardId }}
        lockSource
      />
    {/snippet}
  </LazyDialog>
{/if}

{#if workspace.backend.library && board.board?.workspaceId && citationsCardId}
  {@const cardWorkspaceId = board.board.workspaceId}
  {@const targetCardId = citationsCardId}
  <LazyDialog chunk={cardCitationsChunk} bind:open={citationsOpen}>
    {#snippet children(CardCitationsDialog)}
      <CardCitationsDialog
        bind:open={citationsOpen}
        {workspace}
        workspaceId={cardWorkspaceId}
        cardId={targetCardId}
        containerId={board.boardId}
        canEdit={board.canEdit}
      />
    {/snippet}
  </LazyDialog>
{/if}
