<!--
  What a canvas is worked on with: what is put on it, how a drag on an empty
  place is taken, whether elements keep to the grid, whether the map of the
  whole is shown, laying everything out, showing the frames one after another,
  and its files. A reader who may not change the board has the last three.
-->
<script lang="ts">
  import CircleIcon from '@lucide/svelte/icons/circle';
  import DiamondIcon from '@lucide/svelte/icons/diamond';
  import FrameIcon from '@lucide/svelte/icons/frame';
  import Grid3x3Icon from '@lucide/svelte/icons/grid-3x3';
  import MapIcon from '@lucide/svelte/icons/map';
  import MessageSquareIcon from '@lucide/svelte/icons/message-square';
  import PlayIcon from '@lucide/svelte/icons/play';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import ShapesIcon from '@lucide/svelte/icons/shapes';
  import SquareIcon from '@lucide/svelte/icons/square';
  import SquareDashedIcon from '@lucide/svelte/icons/square-dashed';
  import StickyNoteIcon from '@lucide/svelte/icons/sticky-note';
  import WorkflowIcon from '@lucide/svelte/icons/workflow';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ReferenceTarget, ShapeKind } from '$lib/logic/canvas-items.ts';
  import type { Point } from '$lib/logic/viewport.ts';

  import { getCanvas } from './canvas-context.ts';
  import CanvasFiles from './CanvasFiles.svelte';
  import ReferencePicker from './ReferencePicker.svelte';

  interface Props {
    /** Whether a drag on an empty place selects, in place of moving the plane. */
    marquee: boolean;
    /** Whether the map is shown. */
    map: boolean;
    /** The middle of what is on screen, where a new element goes. */
    middle: () => Point;
    onAddCard: () => void;
    onPresent: () => void;
    /** Everything was laid out anew: it is to be shown whole. */
    onLaidOut: () => void;
  }

  let {
    marquee = $bindable(),
    map = $bindable(),
    middle,
    onAddCard,
    onPresent,
    onLaidOut,
  }: Props = $props();

  const canvas = getCanvas();
  const whiteboard = $derived(canvas.whiteboard);
  const full = $derived(whiteboard.full);

  const SHAPE_ACTIONS: readonly [ShapeKind, () => string, MenuAction['icon']][] = [
    ['rect', m.canvas_shape_rect, SquareIcon],
    ['ellipse', m.canvas_shape_ellipse, CircleIcon],
    ['diamond', m.canvas_shape_diamond, DiamondIcon],
    ['callout', m.canvas_shape_callout, MessageSquareIcon],
  ];
  const shapes: MenuAction[] = $derived(
    SHAPE_ACTIONS.map(([shape, label, icon]) => ({
      id: shape,
      label: label(),
      ...(icon && { icon }),
      // Once the menu gave the focus back, so that the label is written in at once.
      afterClose: () => void whiteboard.addShape(shape, middle()),
    })),
  );

  async function layout(direction: 'TB' | 'LR'): Promise<void> {
    try {
      await whiteboard.layout(direction);
      onLaidOut();
    } catch (error) {
      // The layout is read on demand: offline, or after a new version was put out, it may not be.
      canvas.board.workspace.report('load', error);
    }
  }
  const layouts: MenuAction[] = $derived([
    { id: 'TB', label: m.canvas_layout_down(), run: () => void layout('TB') },
    { id: 'LR', label: m.canvas_layout_right(), run: () => void layout('LR') },
  ]);
  const chosen = (on: boolean) => (on ? 'bg-accent' : undefined);
</script>

<div
  data-testid="canvas-toolbar"
  style:max-width="calc(100% - 1rem)"
  class="absolute top-2 right-2 flex flex-wrap items-center justify-end gap-1 rounded-lg border bg-background/95 p-1 shadow-sm"
>
  {#if canvas.writes}
    <IconButton label={m.canvas_add_card()} data-testid="canvas-add-card" onclick={onAddCard}>
      <PlusIcon />
    </IconButton>
    <IconButton
      label={m.canvas_add_note()}
      data-testid="canvas-add-sticky"
      disabled={full}
      onclick={() => void whiteboard.addSticky(middle())}
    >
      <StickyNoteIcon />
    </IconButton>
    <IconButton
      label={m.canvas_add_frame()}
      data-testid="canvas-add-frame"
      disabled={full}
      onclick={() => void whiteboard.addFrame(middle())}
    >
      <FrameIcon />
    </IconButton>
    <ActionMenu title={m.canvas_add_shape()} actions={shapes}>
      {#snippet trigger(props)}
        <IconButton
          {...props}
          label={m.canvas_add_shape()}
          data-testid="canvas-add-shape"
          disabled={full}
        >
          <ShapesIcon />
        </IconButton>
      {/snippet}
    </ActionMenu>
    <ReferencePicker
      disabled={full}
      onPick={(kind: ReferenceTarget, id: string) =>
        void whiteboard.addReference(kind, id, middle())}
    />
    <IconButton
      label={m.canvas_marquee()}
      aria-pressed={marquee}
      class={chosen(marquee)}
      data-testid="canvas-marquee"
      onclick={() => (marquee = !marquee)}
    >
      <SquareDashedIcon />
    </IconButton>
    <IconButton
      label={m.canvas_snap()}
      aria-pressed={whiteboard.snaps}
      class={chosen(whiteboard.snaps)}
      data-testid="canvas-snap"
      onclick={() => (whiteboard.snaps = !whiteboard.snaps)}
    >
      <Grid3x3Icon />
    </IconButton>
    <ActionMenu title={m.canvas_layout()} actions={layouts}>
      {#snippet trigger(props)}
        <IconButton {...props} label={m.canvas_layout()} data-testid="canvas-layout">
          <WorkflowIcon />
        </IconButton>
      {/snippet}
    </ActionMenu>
  {:else}
    <span class="px-2 text-xs text-muted-foreground" data-testid="canvas-view-only">
      {m.canvas_view_only()}
    </span>
  {/if}
  <IconButton
    label={m.canvas_map()}
    aria-pressed={map}
    class={chosen(map)}
    data-testid="canvas-map"
    onclick={() => (map = !map)}
  >
    <MapIcon />
  </IconButton>
  {#if whiteboard.slides.length > 0}
    <IconButton label={m.canvas_present()} data-testid="canvas-present" onclick={onPresent}>
      <PlayIcon />
    </IconButton>
  {/if}
  <CanvasFiles board={canvas.board} view={canvas.view} pictures={canvas} />
</div>
