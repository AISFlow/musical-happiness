<!--
  The open card dialog over `BoardPage.svelte`, with its personal-timer header
  action, fetched on first card open and kept mounted while the board stays open.
-->
<script lang="ts">
  import CardDialog from '$lib/features/card/CardDialog.svelte';
  import type { BoardView } from '$lib/logic/wire.ts';
  import type { BoardStore, CardStore, Workspace } from '$lib/state/index.ts';

  import { isSharedRoute, type Router } from './router.svelte.ts';
  import TimeTargetControl from './TimeTargetControl.svelte';

  interface Props {
    workspace: Workspace;
    board: BoardStore;
    view: BoardView;
    router: Router;
    cardId: string | undefined;
    cardHref: (cardId: string) => string;
    onOpenCard: (cardId: string) => void;
  }

  let { workspace, board, view, router, cardId, cardHref, onOpenCard }: Props = $props();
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
  {/snippet}
</CardDialog>
