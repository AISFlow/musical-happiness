<!--
  A sticky note: words on a sheet of colored paper. Two presses, or Enter on
  the note, write on it; its corners size it.
-->
<script lang="ts">
  import { NodeResizer, type NodeProps } from '@xyflow/svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { STICKY_TEXT_MAX } from '$lib/logic/canvas-items.ts';

  import { getCanvas } from './canvas-context.ts';
  import EditableText from './EditableText.svelte';
  import type { StickyFlowNode } from './flow-nodes.ts';
  import NodeHandles from './NodeHandles.svelte';
  import { colorOfItem, tintStyle } from './tints.ts';

  let { id, data, selected }: NodeProps<StickyFlowNode> = $props();

  const canvas = getCanvas();
  const editing = $derived(canvas.writes && canvas.whiteboard.editing === id);
</script>

<NodeResizer isVisible={selected && canvas.writes} minWidth={40} minHeight={40} />
<!-- svelte-ignore a11y_no_static_element_interactions (Enter on the node writes on it too) -->
<div
  class={['note', selected && 'chosen']}
  style={tintStyle(colorOfItem(data.item))}
  ondblclick={() => (canvas.whiteboard.editing = id)}
>
  <EditableText
    value={data.item.text}
    max={STICKY_TEXT_MAX}
    label={m.canvas_note_text()}
    multiline
    {editing}
    draft={canvas.whiteboard.drafts.get(id)}
    onWrite={(words: string) => void canvas.whiteboard.write(id, 'text', words)}
    onCancel={() => {
      canvas.whiteboard.leave(id);
    }}
  />
</div>
<NodeHandles />

<style>
  .note {
    display: flex;
    height: 100%;
    overflow: hidden;
    border: 1px solid color-mix(in oklab, var(--tint), var(--foreground) 14%);
    border-radius: 4px;
    background: var(--tint);
    padding: 12px;
    color: var(--foreground);
    font-size: 14px;
    line-height: 20px;
    box-shadow: 0 2px 6px color-mix(in oklab, var(--foreground) 14%, transparent);
  }
  .chosen {
    border-color: var(--primary);
  }
</style>
