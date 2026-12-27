<!--
  The four places on the sides of an element where an arrow is drawn from and
  to: seen on the element under the pointer, on one selected, and on every one
  while an arrow is being drawn. None where the reader changes nothing. They
  are for a pointer, and no buttons to a screen reader: two elements selected
  are joined with a button of their own (SelectionBar.svelte).
-->
<script lang="ts">
  import { Handle, Position } from '@xyflow/svelte';

  import { getCanvas } from './canvas-context.ts';

  const canvas = getCanvas();
  const SIDES = [Position.Top, Position.Right, Position.Bottom, Position.Left];
</script>

{#each SIDES as side (side)}
  <Handle
    id={side}
    type="source"
    position={side}
    isConnectable={canvas.writes}
    role="presentation"
    aria-hidden="true"
  />
{/each}
