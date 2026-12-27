<!--
  The frames of a canvas shown one after another, each filling the screen, as
  the slides of a talk: in the order they are numbered. → and Space go on, ←
  goes back, Escape ends it, and so does leaving full screen; the list jumps to
  any. Where the browser has no full screen, the canvas covers the page. Tab
  stays in the bar, and keys pressed in what opened over it are not taken. The
  view moves for this reader alone, and goes back to where it was at the end
  (CanvasView.svelte).
-->
<script lang="ts">
  import ChevronLeftIcon from '@lucide/svelte/icons/chevron-left';
  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
  import XIcon from '@lucide/svelte/icons/x';
  import { Panel, useSvelteFlow } from '@xyflow/svelte';
  import { untrack } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { FrameItem } from '$lib/logic/canvas-items.ts';

  import { filledBy } from './canvas.ts';

  interface Props {
    /** The frames in the order they are shown, by their names. */
    slides: readonly (readonly [string, FrameItem])[];
    /** The canvas, as large as it is: full screen, it is shown anew in the new size. */
    width: number;
    height: number;
    onEnd: () => void;
  }

  let { slides, width, height, onEnd }: Props = $props();

  const flow = useSvelteFlow();
  /** The frame shown, by its name: one moved among the others stays the one shown. */
  // svelte-ignore state_referenced_locally (made anew for each presentation)
  let shown = $state(slides[0]?.[0]);
  let last = 0;
  const at = $derived(slides.findIndex(([id]) => id === shown));
  const frame = $derived(slides[at]?.[1]);
  const titleOf = (one: FrameItem | undefined) => one?.title || m.canvas_frame_untitled();

  /** How long going from one frame to the next takes. */
  const GLIDE = 600;
  /** The room around a frame, and what the bar takes below it. */
  const MARGIN = 24;
  const BAR = 48;

  // The frame shown went away: the one after it is shown, or nothing is left to show.
  $effect(() => {
    if (at >= 0) {
      last = at;
      return;
    }
    const next = slides[Math.min(last, slides.length - 1)];
    if (next) shown = next[0];
    else onEnd();
  });

  let room = '';
  $effect(() => {
    if (!frame || width === 0 || height === 0) return;
    const next = filledBy(frame, width, height, MARGIN, BAR);
    const size = `${String(width)}x${String(height)}`;
    // A screen of another size is filled at once: only from frame to frame does it glide.
    const still =
      (room !== '' && room !== size) || matchMedia('(prefers-reduced-motion: reduce)').matches;
    room = size;
    untrack(() => void flow.setViewport(next, { duration: still ? 0 : GLIDE }));
  });

  function go(by: number): void {
    const next = slides[at + by];
    if (next) shown = next[0];
  }

  let bar: HTMLElement | undefined;

  /** The focus goes round the controls of the bar. */
  function onTab(from: EventTarget | null, by: 1 | -1): void {
    const stops = [...(bar?.querySelectorAll<HTMLElement>('button:not(:disabled), select') ?? [])];
    const next = stops.findIndex((stop) => stop === from) + by;
    stops.at(next < 0 ? -1 : next % stops.length)?.focus();
  }

  function onkeydown(event: KeyboardEvent): void {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const { key, target } = event;
    // Nothing has the focus (`body`), or something of the canvas shown.
    const surface = bar?.closest('.svelte-flow');
    if (!(target instanceof Node) || (target !== document.body && !surface?.contains(target))) {
      return;
    }
    // The list has its own use for the arrows, and a button for Space.
    const taken =
      target instanceof HTMLSelectElement || (target instanceof HTMLButtonElement && key === ' ');
    if (key === 'Tab') onTab(target, event.shiftKey ? -1 : 1);
    else if (key === 'Escape') onEnd();
    else if (taken) return;
    else if (key === 'ArrowRight' || key === 'PageDown' || key === ' ') go(1);
    else if (key === 'ArrowLeft' || key === 'PageUp') go(-1);
    else return;
    event.preventDefault();
    event.stopImmediatePropagation();
  }

  function focus(element: HTMLElement): void {
    bar = element;
    element.focus({ preventScroll: true });
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

<Panel position="bottom-center">
  <div
    class="bar rounded-lg border bg-background/95 p-1 shadow-sm"
    role="group"
    aria-label={m.canvas_present()}
    tabindex="-1"
    data-testid="canvas-presentation"
    {@attach focus}
  >
    <IconButton
      label={m.canvas_slide_previous()}
      tooltip={false}
      disabled={at <= 0}
      data-testid="canvas-slide-previous"
      onclick={() => {
        go(-1);
      }}
    >
      <ChevronLeftIcon />
    </IconButton>
    <p class="said text-sm" aria-live="polite" data-testid="canvas-slide">
      {at + 1} / {slides.length} · {titleOf(frame)}
    </p>
    <IconButton
      label={m.canvas_slide_next()}
      tooltip={false}
      disabled={at >= slides.length - 1}
      data-testid="canvas-slide-next"
      onclick={() => {
        go(1);
      }}
    >
      <ChevronRightIcon />
    </IconButton>
    <select
      class="jump rounded-md border bg-background text-sm"
      aria-label={m.canvas_slide_jump()}
      data-testid="canvas-slide-jump"
      bind:value={shown}
    >
      {#each slides as [id, one], index (id)}
        <option value={id}>{index + 1}. {titleOf(one)}</option>
      {/each}
    </select>
    <IconButton
      label={m.canvas_present_end()}
      tooltip={false}
      data-testid="canvas-present-end"
      onclick={onEnd}
    >
      <XIcon />
    </IconButton>
  </div>
</Panel>

<style>
  .bar {
    display: flex;
    max-width: calc(100vw - 2rem);
    align-items: center;
    gap: 6px;
    outline: none;
  }
  .said {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }
  .jump {
    width: 7rem;
    min-height: 32px;
    padding-inline: 6px;
  }
</style>
