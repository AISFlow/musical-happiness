<!--
  The canvas as a JSON Canvas file (`.canvas`), the file Obsidian keeps a
  canvas in: saved, its cards nodes where they stand and its card relations
  edges (`exportCanvas`); and brought in, each text node becomes a card where
  it stood and each edge between two of them a relation (`importCanvas`), 5 MiB
  and 500 nodes at most. Bringing in writes the board: one who may write it alone.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import UploadIcon from '@lucide/svelte/icons/upload';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardView } from '$lib/logic/wire.ts';
  import { saveBlob } from '$lib/save.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { CANVAS_IMPORT_MAX_BYTES } from '$lib/state/knowledge-types.ts';

  interface Props {
    board: BoardStore;
    view: BoardView;
  }

  let { board, view }: Props = $props();

  const knowledge = $derived(board.workspace.backend.knowledge);
  let field = $state<HTMLInputElement>();
  let busy = $state(false);
  /** What came of the last file brought in, or why it was not. */
  let said = $state('');

  async function save(): Promise<void> {
    if (!knowledge || busy) return;
    busy = true;
    try {
      const file = await knowledge.exportCanvas(board.boardId, view.id);
      saveBlob(file.bytes, file.name);
    } catch (error) {
      board.workspace.report('export', error);
    } finally {
      busy = false;
    }
  }

  async function bring(event: Event & { currentTarget: HTMLInputElement }): Promise<void> {
    const chosen = event.currentTarget;
    const file = chosen.files?.[0];
    // Cleared, so that the same file can be chosen again.
    chosen.value = '';
    if (!file || !knowledge || busy) return;
    if (file.size > CANVAS_IMPORT_MAX_BYTES) {
      said = m.canvas_import_too_large();
      return;
    }
    busy = true;
    said = '';
    try {
      const made = await board.writeJoined(() =>
        knowledge.importCanvas(board.boardId, view.id, file),
      );
      said = m.canvas_imported({
        cards: made.createdCardIds.length,
        relations: made.relations,
        skipped: made.skippedNodes + made.skippedEdges,
      });
    } catch (error) {
      board.workspace.report('import', error);
    } finally {
      busy = false;
    }
  }
</script>

{#if knowledge}
  <IconButton
    label={m.canvas_export()}
    data-testid="canvas-export"
    disabled={busy}
    onclick={() => void save()}
  >
    <DownloadIcon />
  </IconButton>
  {#if board.canEdit}
    <IconButton
      label={m.canvas_import()}
      data-testid="canvas-import"
      disabled={busy}
      onclick={() => field?.click()}
    >
      <UploadIcon />
    </IconButton>
    <input
      bind:this={field}
      type="file"
      accept=".canvas,application/json"
      hidden
      data-testid="canvas-import-file"
      onchange={(event) => void bring(event)}
    />
  {/if}
  <span class="px-2 text-xs text-muted-foreground" role="status" data-testid="canvas-file-said">
    {said}
  </span>
{/if}
