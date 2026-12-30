<!--
  The map of a canvas: every element as a rectangle of its color, and what is in sight clear
  of the shade over the rest. Dragged, it moves the plane with the pointer; the wheel on it
  zooms. It is for the pointer: the keys move the plane itself.
-->
<script lang="ts">
  import { Panel } from '@xyflow/svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { panBy, wheelFactor, type Viewport } from '$lib/logic/viewport.ts';
  import { around } from '$lib/logic/canvas-arrange.ts';

  import { sightOf } from './canvas-window.ts';
  import { mapView, paintMap } from './plane-painting.ts';
  import { painted } from './plane-surface.svelte.ts';
  import type { Whiteboard } from './whiteboard.svelte.ts';

  interface Props {
    whiteboard: Whiteboard;
    view: Viewport;
    /** The size of the screen the plane is shown on. */
    width: number;
    height: number;
    onZoom: (factor: number) => void;
  }

  type MapEvent = PointerEvent & { currentTarget: HTMLElement };

  let { whiteboard, view, width, height, onZoom }: Props = $props();

  const HEIGHT = 120;
  const across = $derived(Math.min(200, width / 3));
  const all = $derived.by(() => {
    const box = around(whiteboard.boxes.values());
    return box && { minX: box.x, minY: box.y, maxX: box.x + box.width, maxY: box.y + box.height };
  });
  const sight = $derived(sightOf(view, width, height));
  const map = $derived(mapView(all, sight, across, HEIGHT));

  const picture = painted(() => {
    const { boxes, canvas } = whiteboard;
    const { items } = canvas;
    return {
      width: across,
      height: HEIGHT,
      view: map,
      paint: (on, paint) => {
        paintMap(on, boxes, items, paint);
      },
    };
  });

  /** Where the pointer that drags was last. */
  let last = { x: 0, y: 0 };

  function onpointerdown({ currentTarget, pointerId, clientX, clientY }: MapEvent): void {
    currentTarget.setPointerCapture(pointerId);
    last = { x: clientX, y: clientY };
  }

  function onpointermove({ currentTarget, pointerId, clientX, clientY }: MapEvent): void {
    if (!currentTarget.hasPointerCapture(pointerId)) return;
    const by = -view.zoom / map.zoom;
    whiteboard.canvas.look(panBy(view, (clientX - last.x) * by, (clientY - last.y) * by));
    last = { x: clientX, y: clientY };
  }
</script>

<Panel position="bottom-right" role="img" aria-label={m.canvas_map()} data-testid="canvas-minimap">
  <div
    class="map"
    role="presentation"
    style:width="{across}px"
    style:height="{HEIGHT}px"
    {onpointerdown}
    {onpointermove}
    onwheel={(event) => {
      event.preventDefault();
      onZoom(wheelFactor(event.deltaY, event.deltaMode));
    }}
  >
    <canvas {@attach picture}></canvas>
    <div
      class="sight"
      style:width="{(sight.maxX - sight.minX) * map.zoom}px"
      style:height="{(sight.maxY - sight.minY) * map.zoom}px"
      style:transform="translate({sight.minX * map.zoom + map.x}px, {sight.minY * map.zoom +
        map.y}px)"
    ></div>
  </div>
</Panel>

<style>
  .map {
    position: relative;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--card);
    touch-action: none;
  }
  canvas {
    display: block;
    width: 100%;
    height: 100%;
  }
  .sight {
    position: absolute;
    top: 0;
    left: 0;
    /* The shade: over all of the map but this. */
    box-shadow: 0 0 0 400px color-mix(in oklab, var(--muted) 65%, transparent);
  }
</style>
