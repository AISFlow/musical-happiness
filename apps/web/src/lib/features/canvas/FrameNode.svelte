<!--
  A frame: a titled section of the canvas, and a slide of its presentation.
  The number before its title is its place among the slides. It is moved by
  its title, and takes along what lies in it; the plane inside it is the
  plane still, to be moved, selected on and pressed.
-->
<script lang="ts">
  import { NodeResizer, type NodeProps } from '@xyflow/svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { FRAME_TITLE_MAX } from '$lib/logic/canvas-items.ts';

  import { getCanvas } from './canvas-context.ts';
  import EditableText from './EditableText.svelte';
  import type { FrameFlowNode } from './flow-nodes.ts';
  import NodeHandles from './NodeHandles.svelte';
  import { colorOfItem, tintStyle } from './tints.ts';

  let { id, data, selected }: NodeProps<FrameFlowNode> = $props();

  const canvas = getCanvas();
  const editing = $derived(canvas.writes && canvas.whiteboard.editing === id);
</script>

<div class={['frame', selected && 'chosen']} style={tintStyle(colorOfItem(data.item))}>
  <!-- svelte-ignore a11y_no_static_element_interactions (Enter on the node names it too) -->
  <div class="head" ondblclick={() => (canvas.whiteboard.editing = id)}>
    <span class="order" data-testid="canvas-slide-order">#{data.slide}</span>
    <EditableText
      value={data.item.title}
      max={FRAME_TITLE_MAX}
      label={m.canvas_frame_title()}
      {editing}
      draft={canvas.whiteboard.drafts.get(id)}
      onWrite={(words: string) => void canvas.whiteboard.write(id, 'title', words)}
      onCancel={() => {
        canvas.whiteboard.leave(id);
      }}
    />
  </div>
</div>
<div class="grips">
  <NodeResizer isVisible={selected && canvas.writes} minWidth={40} minHeight={40} />
</div>
<NodeHandles />

<style>
  .frame {
    height: 100%;
    border: 1.5px solid color-mix(in oklab, var(--tint), var(--foreground) 25%);
    border-radius: 10px;
    background: color-mix(in oklab, var(--tint) 30%, transparent);
  }
  .chosen {
    border-color: var(--primary);
  }
  .head {
    display: flex;
    max-width: 100%;
    width: fit-content;
    max-height: 100%;
    align-items: center;
    gap: 8px;
    overflow: hidden;
    padding: 8px 12px;
    font-size: 16px;
    font-weight: 600;
    line-height: 22px;
    color: var(--foreground);
    pointer-events: auto;
    cursor: grab;
  }
  .order {
    border-radius: 6px;
    background: var(--tint);
    padding: 0 6px;
    font-size: 13px;
    font-variant-numeric: tabular-nums;
  }
  .grips {
    display: contents;
    pointer-events: auto;
  }
</style>
