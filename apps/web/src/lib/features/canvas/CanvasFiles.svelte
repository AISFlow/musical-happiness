<!--
  The canvas as a JSON Canvas file (`.canvas`), the file Obsidian keeps a
  canvas in: saved, its cards and items nodes where they stand and its card
  relations and drawn arrows edges (`exportCanvas`); and brought in, each text
  node becomes a card where it stood, each edge between two of them a
  relation, and what a canvas of ours saved comes back as it was
  (`importCanvas`), 5 MiB at most. Bringing in writes the board: one who may
  write it alone. And the canvas as a picture (picture.ts), drawn in the
  browser of what its reader sees: SVG, or PNG at twice its size.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import ImageDownIcon from '@lucide/svelte/icons/image-down';
  import UploadIcon from '@lucide/svelte/icons/upload';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardView } from '$lib/logic/wire.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { CANVAS_IMPORT_MAX_BYTES } from '$lib/state/knowledge-types.ts';

  import type { CanvasContext } from './canvas-context.ts';

  interface Props {
    board: BoardStore;
    view: BoardView;
    /** What a picture is drawn from: none is offered without it. */
    pictures?: CanvasContext;
  }

  let { board, view, pictures }: Props = $props();

  const knowledge = $derived(board.workspace.backend.knowledge);
  let field = $state<HTMLInputElement>();
  let busy = $state(false);
  /** What came of the last file brought in, or why it was not. */
  let said = $state('');

  /** Saves the file `make` answers, under its name; one that fails is told. */
  async function save(make: () => Promise<{ bytes: Blob; name: string }>): Promise<void> {
    if (busy) return;
    busy = true;
    try {
      const file = await make();
      saveBlob(file.bytes, file.name);
    } catch (error) {
      board.workspace.report('export', error);
    } finally {
      busy = false;
    }
  }

  async function drawn(of: CanvasContext, kind: 'svg' | 'png') {
    const { pngOf, svgOf } = await import('./picture.ts');
    const bytes = await (kind === 'svg' ? svgOf(of) : pngOf(of));
    return { bytes, name: fileName(view.title, `.${kind}`, 'canvas') };
  }

  const kinds: MenuAction[] = $derived(
    pictures
      ? [
          {
            id: 'svg',
            label: m.canvas_save_svg(),
            run: () => void save(() => drawn(pictures, 'svg')),
          },
          {
            id: 'png',
            label: m.canvas_save_png(),
            run: () => void save(() => drawn(pictures, 'png')),
          },
        ]
      : [],
  );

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
      // The cards are there, and the view did not take where they were nor what lay beside them.
      if (!made.placed) said += ` ${m.canvas_import_unplaced()}`;
    } catch (error) {
      board.workspace.report('import', error);
    } finally {
      busy = false;
    }
  }
</script>

{#if pictures}
  <ActionMenu title={m.canvas_save_picture()} actions={kinds}>
    {#snippet trigger(props)}
      <IconButton
        {...props}
        label={m.canvas_save_picture()}
        data-testid="canvas-save-picture"
        disabled={busy}
      >
        <ImageDownIcon />
      </IconButton>
    {/snippet}
  </ActionMenu>
{/if}
{#if knowledge}
  <IconButton
    label={m.canvas_export()}
    data-testid="canvas-export"
    disabled={busy}
    onclick={() => void save(() => knowledge.exportCanvas(board.boardId, view.id))}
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
  <span
    class={['text-xs text-muted-foreground', said && 'px-2']}
    role="status"
    data-testid="canvas-file-said"
  >
    {said}
  </span>
{/if}
