<!--
  A shape: a rectangle, an ellipse, a diamond or a callout with a label in it.
  Two presses, or Enter on the shape, write the label.
-->
<script lang="ts">
  import { NodeResizer, type NodeProps } from '@xyflow/svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { SHAPE_LABEL_MAX } from '$lib/logic/canvas-items.ts';
  import { shapePath } from '$lib/logic/canvas-paths.ts';

  import { getCanvas } from './canvas-context.ts';
  import EditableText from './EditableText.svelte';
  import type { ShapeFlowNode } from './flow-nodes.ts';
  import NodeHandles from './NodeHandles.svelte';
  import { colorOfItem, tintStyle } from './tints.ts';

  let { id, data, selected }: NodeProps<ShapeFlowNode> = $props();

  const canvas = getCanvas();
  const item = $derived(data.item);
  const editing = $derived(canvas.writes && canvas.whiteboard.editing === id);
</script>

<NodeResizer isVisible={selected && canvas.writes} minWidth={40} minHeight={40} />
<!-- svelte-ignore a11y_no_static_element_interactions (Enter on the node writes in it too) -->
<div
  class={['shape', item.shape, selected && 'chosen']}
  style={tintStyle(colorOfItem(item))}
  ondblclick={() => (canvas.whiteboard.editing = id)}
>
  <svg width={item.width} height={item.height} overflow="visible" aria-hidden="true">
    <path d={shapePath(item.shape, item.width, item.height)} />
  </svg>
  <div class="label">
    <EditableText
      value={item.label}
      max={SHAPE_LABEL_MAX}
      label={m.canvas_shape_label()}
      {editing}
      draft={canvas.whiteboard.drafts.get(id)}
      onWrite={(words: string) => void canvas.whiteboard.write(id, 'label', words)}
      onCancel={() => {
        canvas.whiteboard.leave(id);
      }}
    />
  </div>
</div>
<NodeHandles />

<style>
  .shape {
    position: relative;
    height: 100%;
  }
  svg {
    position: absolute;
    inset: 0;
  }
  path {
    fill: var(--tint);
    stroke: color-mix(in oklab, var(--tint), var(--foreground) 35%);
    stroke-width: 1.5;
  }
  .chosen path {
    stroke: var(--primary);
  }
  .label {
    position: absolute;
    inset: 8%;
    display: flex;
    align-items: center;
    justify-content: center;
    text-align: center;
    font-size: 14px;
    line-height: 20px;
    color: var(--foreground);
  }
  .diamond .label {
    inset: 24%;
  }
  .ellipse .label {
    inset: 15%;
  }
  .callout .label {
    inset: 6% 8% 24%;
  }
</style>
