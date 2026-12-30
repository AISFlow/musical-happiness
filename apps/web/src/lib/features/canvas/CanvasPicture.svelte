<!--
  What is in sight on a canvas and is not made (canvas-window.svelte.ts), painted on one
  surface that lies under the elements and over the frames, whatever the plane does. It is for
  the eye: a screen reader goes to the elements, which Tab makes one after another.
-->
<script lang="ts">
  import { ViewportPortal } from '@xyflow/svelte';

  import { keptList } from '$lib/logic/kept-list.ts';
  import type { Viewport } from '$lib/logic/viewport.ts';

  import { getCanvas } from './canvas-context.ts';
  import type { CanvasWindow } from './canvas-window.svelte.ts';
  import { sightOf } from './canvas-window.ts';
  import { cardFeet } from './card-foot.ts';
  import { titleOfReference } from './cited-papers.svelte.ts';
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

  const canvas = getCanvas();
  const shownProperties = $derived.by(keptList(() => canvas.view.fields.shownProperties));
  const footOf = $derived.by(() => {
    const { board } = canvas;
    const { locale, regional } = board.workspace;
    const { timeZone, hourCycle } = regional;
    return cardFeet(board, shownProperties, { locale, timeZone, hourCycle });
  });
  /** Those of every reference, in sight or not: they are asked for together, and a picture saved of the canvas has them. */
  const titles = $derived.by(() => {
    const { board, papers } = canvas;
    const items = Object.entries(whiteboard.canvas.items);
    return Object.fromEntries(
      items.flatMap(([id, item]) =>
        item.kind === 'reference' ? [[id, titleOfReference(item, papers, board.workspace)]] : [],
      ),
    );
  });

  const picture = painted(() => {
    const { nodes, edges } = whiteboard;
    const { isMade } = elements;
    const sight = sightOf(view, width, height);
    const { zoom } = view;
    const [feet, named] = [footOf, titles];
    return {
      width,
      height,
      view,
      paint: (on, paint, font) => {
        const titleOf = (id: string) => named[id];
        paintPlane(on, nodes, edges, isMade, { sight, zoom, paint, font, footOf: feet, titleOf });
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
