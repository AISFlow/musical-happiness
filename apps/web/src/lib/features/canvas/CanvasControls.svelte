<!-- How near the canvas is looked at: out, how near it is, in, and everything on screen. -->
<script lang="ts">
  import ScanIcon from '@lucide/svelte/icons/scan';
  import ZoomInIcon from '@lucide/svelte/icons/zoom-in';
  import ZoomOutIcon from '@lucide/svelte/icons/zoom-out';
  import { Controls } from '@xyflow/svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    zoom: number;
    /** A narrow canvas, where how near it is is only said. */
    narrow: boolean;
    onZoom: (factor: number) => void;
    onFit: () => void;
  }

  let { zoom, narrow, onZoom, onFit }: Props = $props();

  const STEP = 1.25;
  const percent = $derived(Math.round(zoom * 100));
</script>

<Controls
  position="bottom-left"
  orientation="horizontal"
  showZoom={false}
  showFitView={false}
  showLock={false}
  class="canvas-controls"
>
  <IconButton
    label={m.canvas_zoom_out()}
    tooltipSide="top"
    data-testid="canvas-zoom-out"
    onclick={() => {
      onZoom(1 / STEP);
    }}
  >
    <ZoomOutIcon />
  </IconButton>
  <span
    class={narrow ? 'sr-only' : 'min-w-11 text-center text-xs text-muted-foreground tabular-nums'}
    data-testid="canvas-zoom"
    aria-live="polite"
  >
    <span class="sr-only">{m.canvas_zoom_level({ percent })}</span>
    <span aria-hidden="true">{percent}%</span>
  </span>
  <IconButton
    label={m.canvas_zoom_in()}
    tooltipSide="top"
    data-testid="canvas-zoom-in"
    onclick={() => {
      onZoom(STEP);
    }}
  >
    <ZoomInIcon />
  </IconButton>
  <IconButton label={m.canvas_fit()} tooltipSide="top" data-testid="canvas-fit" onclick={onFit}>
    <ScanIcon />
  </IconButton>
</Controls>
