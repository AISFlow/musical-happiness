<!--
  A page of a wiki or a paper of the library, shown on the canvas as the
  reader may see it: its title and how it begins, or its authors, read for
  each reader (reference-titles.svelte.ts, `resolveCitekeys`) and kept nowhere
  on the board. A press on the title goes there. A reader who may not see it,
  and one on a public link, is told no more than the caption of the reference.
  A page is shown only where what is named is a page: never an entry of a
  diary, nor anything else.
-->
<script lang="ts">
  import BookOpenIcon from '@lucide/svelte/icons/book-open';
  import FileTextIcon from '@lucide/svelte/icons/file-text';
  import { NodeResizer, type NodeProps } from '@xyflow/svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { leavePaperJump } from '$lib/state/paper-jump.svelte.ts';
  import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';

  import { getCanvas } from './canvas-context.ts';
  import { bylineOf } from './cited-papers.svelte.ts';
  import { labelOfReference, nameOfTarget, type ReferenceFlowNode } from './flow-nodes.ts';
  import NodeHandles from './NodeHandles.svelte';
  import PageBeginning from './PageBeginning.svelte';

  let { id, data, selected }: NodeProps<ReferenceFlowNode> = $props();

  const canvas = getCanvas();
  const item = $derived(data.item);
  const KindIcon = $derived(item.targetKind === 'wiki' ? FileTextIcon : BookOpenIcon);
  const workspace = $derived(canvas.board.workspace);
  const titles = $derived(referenceTitles(workspace));
  const linked = $derived(item.targetKind === 'wiki' ? titles.of(item.targetId) : undefined);
  const page = $derived(linked?.kind === 'page' ? linked : undefined);
  const paper = $derived(item.targetKind === 'paper' ? canvas.papers.of(item.targetId) : undefined);
  const asking = $derived(item.targetKind === 'wiki' ? linked === undefined : paper === undefined);
  const title = $derived(
    item.title ??
      (page && (page.title || m['KanbanCard.untitled']())) ??
      (paper && (paper.title ?? paper.citekey ?? item.targetId)),
  );
  const places = $derived(titles.places);
  const goes = $derived(
    page ? places?.href(page) !== undefined : paper ? places?.openLibrary !== undefined : false,
  );

  function open(event: MouseEvent): void {
    if (event.ctrlKey || event.metaKey || event.shiftKey) return;
    // The canvas may be gone before Svelte Flow hears of the click, which would select there.
    event.stopPropagation();
    const workspaceId = workspace.info?.id;
    if (page) places?.open(page);
    else if (paper && workspaceId && places?.openLibrary) {
      const { ownerId, libraryId, itemKey, davNodeId } = paper;
      const ref = { kind: 'item', ownerId, libraryId, itemKey, davNodeId } as const;
      leavePaperJump({ workspaceId, ref, page: 1 });
      places.openLibrary(workspaceId);
    }
  }
</script>

<NodeResizer isVisible={selected && canvas.writes} minWidth={40} minHeight={40} />
<div class={['reference bg-card text-card-foreground', selected && 'chosen']}>
  <div class="named" id={labelOfReference(id)}>
    <p class="kind text-muted-foreground">
      <KindIcon class="size-3.5" aria-hidden="true" />{nameOfTarget(item.targetKind)}
    </p>
    {#if goes}
      <button
        type="button"
        tabindex="-1"
        class="title"
        data-canvas-open
        data-testid="canvas-reference-open"
        onclick={open}
      >
        {#if page?.icon}<span aria-hidden="true">{page.icon}</span>{/if}
        <span class="line-clamp-2 wrap-anywhere">{title}</span>
      </button>
    {:else}
      <p class="title">
        <span class="line-clamp-2 wrap-anywhere">
          {title ?? (asking ? m.canvas_reference_loading() : m.canvas_reference_unseen())}
        </span>
      </p>
    {/if}
  </div>
  {#if page}
    {#key page.id}<PageBeginning {workspace} pageId={page.id} />{/key}
  {:else if paper}
    <p class="more text-muted-foreground">
      {bylineOf(paper)}{#if paper.venue}<br />{paper.venue}{/if}
    </p>
  {/if}
</div>
<NodeHandles />

<style>
  .reference {
    display: flex;
    height: 100%;
    flex-direction: column;
    gap: 4px;
    overflow: hidden;
    border: 1px solid var(--border);
    border-inline-start: 4px solid var(--ring);
    border-radius: 8px;
    padding: 10px 12px;
    font-size: 14px;
    line-height: 19px;
    box-shadow: 0 1px 3px color-mix(in oklab, var(--foreground) 12%, transparent);
  }
  .chosen {
    border-color: var(--primary);
  }
  .named {
    display: contents;
  }
  .kind {
    display: flex;
    flex: none;
    align-items: center;
    gap: 5px;
    font-size: 12px;
  }
  .title {
    display: flex;
    flex: none;
    gap: 6px;
    text-align: start;
    font-weight: 600;
  }
  button.title {
    cursor: pointer;
    outline: none;
  }
  button.title:hover {
    text-decoration: underline;
  }
  .more {
    min-height: 0;
    overflow: hidden;
    font-size: 13px;
    line-height: 18px;
  }
</style>
