<!--
  What is in sight on a canvas and is not made (canvas-window.svelte.ts), painted on one
  surface that lies under the elements and over the frames, whatever the plane does. It is for
  the eye: a screen reader goes to the elements, which Tab makes one after another.
-->
<script lang="ts">
  import { ViewportPortal } from '@xyflow/svelte';

  import type { Viewport } from '$lib/logic/viewport.ts';

  import type { CanvasWindow } from './canvas-window.svelte.ts';
  import { sightOf } from './canvas-window.ts';
  import { paintPlane } from './plane-painting.ts';
  import { painted } from './plane-surface.svelte.ts';
  import type { Whiteboard } from './whiteboard.svelte.ts';

  interface Props {
    whiteboard: Whiteboard;
    elements: CanvasWindow;
    view: Viewport;
    width: number;
    height: number;
  }

  let { whiteboard, elements, view, width, height }: Props = $props();

  const picture = painted(() => {
    const { nodes, edges } = whiteboard;
    const { isMade } = elements;
    const sight = sightOf(view, width, height);
    const { zoom } = view;
    return {
      width,
      height,
      view,
      paint: (on, paint, font) => {
        paintPlane(on, nodes, edges, isMade, { sight, zoom, paint, font });
      },
    };
  });
</script>

<ViewportPortal target="back">
  <!-- It stays where the screen is: the move of the plane it lies on is taken back. -->
  <canvas
    data-testid="canvas-picture"
    aria-hidden="true"
    style:width="{width}px"
    style:height="{height}px"
    style:transform="scale({1 / view.zoom}) translate({-view.x}px, {-view.y}px)"
    {@attach picture}
  ></canvas>
</ViewportPortal>

<style>
  canvas {
    position: absolute;
    top: 0;
    left: 0;
    max-width: none;
    transform-origin: 0 0;
    pointer-events: none;
  }
</style>
