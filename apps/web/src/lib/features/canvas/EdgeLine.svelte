<!--
  A line of the canvas. The one of a relation between two cards is thin and
  dashed, and only shown: the cards hold it. One drawn by hand is selected by
  a press; two presses write its label.
-->
<script lang="ts">
  import { BaseEdge, EdgeLabel, type EdgeProps } from '@xyflow/svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { EDGE_LABEL_MAX } from '$lib/logic/canvas-items.ts';
  import { arrowsOf } from '$lib/logic/canvas-paths.ts';

  import { headId } from './arrow-heads.ts';
  import { getCanvas } from './canvas-context.ts';
  import EditableText from './EditableText.svelte';
  import type { CanvasFlowEdge } from './flow-nodes.ts';
  import { tintToken } from './tints.ts';

  let { id, data, selected }: EdgeProps<CanvasFlowEdge> = $props();

  const canvas = getCanvas();
  const edge = $derived(data?.edge);
  const curve = $derived(data?.curve);
  const heads = $derived(edge ? arrowsOf(edge) : { start: false, end: true });
  const color = $derived(selected ? 'selected' : edge?.color);
  const stroke = $derived.by(() => {
    if (selected) return 'var(--primary)';
    return edge?.color
      ? `color-mix(in oklab, var(${tintToken(edge.color)}), var(--foreground) 30%)`
      : 'var(--muted-foreground)';
  });
  const editing = $derived(canvas.writes && canvas.whiteboard.editing === id);
  const head = (shown: boolean) => (shown ? `url(#${headId(canvas.view.id, color)})` : undefined);
</script>

{#if curve}
  <BaseEdge
    path={curve.path}
    markerStart={head(heads.start)}
    markerEnd={head(heads.end)}
    interactionWidth={edge ? 24 : 0}
    style="stroke: {stroke}; stroke-width: {edge ? 2 : 1.25}; {edge?.dashed || !edge
      ? 'stroke-dasharray: 6 5'
      : ''}"
  />
  {#if edge && (edge.label || editing)}
    <EdgeLabel x={curve.middle.x} y={curve.middle.y} selectEdgeOnClick transparent>
      <!-- svelte-ignore a11y_no_static_element_interactions (the bar of the selected arrow writes it too) -->
      <div
        class={['label', editing && 'writing']}
        data-testid="canvas-edge-label"
        ondblclick={(event) => {
          event.stopPropagation();
          if (canvas.writes) canvas.whiteboard.editing = id;
        }}
      >
        <EditableText
          value={edge.label ?? ''}
          max={EDGE_LABEL_MAX}
          label={m.canvas_edge_label()}
          {editing}
          draft={canvas.whiteboard.drafts.get(id)}
          onWrite={(label: string) => void canvas.whiteboard.writeEdge(id, label)}
          onCancel={() => {
            canvas.whiteboard.leave(id);
          }}
        />
      </div>
    </EdgeLabel>
  {/if}
{/if}

<style>
  .label {
    max-width: 220px;
    border-radius: 6px;
    background: var(--background);
    padding: 2px 8px;
    color: var(--foreground);
    font-size: 13px;
    line-height: 18px;
    text-align: center;
  }
  .writing {
    width: 200px;
    box-shadow: 0 0 0 2px var(--ring);
  }
</style>
