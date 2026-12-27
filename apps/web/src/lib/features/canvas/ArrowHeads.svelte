<!--
  The heads the arrows of a canvas end in (EdgeLine.svelte names them): one of
  each color, as a line cannot yet lend its color to its head in every browser.
-->
<script lang="ts">
  import { CANVAS_COLORS } from '$lib/logic/canvas-items.ts';

  import { headId, type HeadColor } from './arrow-heads.ts';
  import { tintToken } from './tints.ts';

  let { viewId }: { viewId: string } = $props();

  const COLORS: readonly HeadColor[] = [undefined, 'selected', ...CANVAS_COLORS];

  function fillOf(color: HeadColor): string {
    if (!color) return 'var(--muted-foreground)';
    if (color === 'selected') return 'var(--primary)';
    return `color-mix(in oklab, var(${tintToken(color)}), var(--foreground) 30%)`;
  }
</script>

<svg width="0" height="0" style="position: absolute" aria-hidden="true">
  <defs>
    {#each COLORS as color (color)}
      <marker
        id={headId(viewId, color)}
        viewBox="0 0 10 10"
        refX="9"
        refY="5"
        markerWidth="14"
        markerHeight="14"
        markerUnits="userSpaceOnUse"
        orient="auto-start-reverse"
      >
        <path d="M0 0 L10 5 L0 10 z" style:fill={fillOf(color)} />
      </marker>
    {/each}
  </defs>
</svg>
