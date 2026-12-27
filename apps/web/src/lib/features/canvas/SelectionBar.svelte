<!--
  What is done to what is selected on a canvas: its color; of an arrow, the
  ends it shows, whether it is dashed and its label; of a frame, its place
  among the slides; of two elements, an arrow between them; of two or more, how they line up, and of three
  how they are spread; and taking away what is not a card.
-->
<script lang="ts">
  import ArrowLeftRightIcon from '@lucide/svelte/icons/arrow-left-right';
  import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';
  import AlignCenterIcon from '@lucide/svelte/icons/align-horizontal-justify-center';
  import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
  import ChevronUpIcon from '@lucide/svelte/icons/chevron-up';
  import MinusIcon from '@lucide/svelte/icons/minus';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import SplineIcon from '@lucide/svelte/icons/spline';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Alignment } from '$lib/logic/canvas-arrange.ts';
  import { CANVAS_COLORS, type DrawnEdge } from '$lib/logic/canvas-items.ts';
  import { arrowsOf } from '$lib/logic/canvas-paths.ts';

  import { getCanvas } from './canvas-context.ts';
  import { colorOfItem, tintName, tintToken } from './tints.ts';

  const canvas = getCanvas();
  const whiteboard = $derived(canvas.whiteboard);
  const items = $derived(whiteboard.selectedItems);
  const edges = $derived(whiteboard.selectedEdges);
  const count = $derived(whiteboard.selectedBoxes.size);
  const tinted = $derived(items.filter(([, item]) => item.kind !== 'reference'));
  /** The one color of all that has one, if it is one. */
  const color = $derived.by(() => {
    const colors = new Set([
      ...tinted.map(([, item]) => colorOfItem(item)),
      ...edges.map(([, edge]) => edge.color ?? 'neutral'),
    ]);
    return colors.size === 1 ? [...colors][0] : undefined;
  });
  const onlyEdge = $derived(edges.length === 1 && count === 0 ? edges[0] : undefined);
  const onlyFrame = $derived(
    count === 1 && edges.length === 0 && items[0]?.[1].kind === 'frame' ? items[0][0] : undefined,
  );
  const slide = $derived(whiteboard.slides.findIndex(([id]) => id === onlyFrame));

  const ALIGNMENTS: readonly [Alignment, () => string][] = [
    ['left', m.canvas_align_left],
    ['center', m.canvas_align_center],
    ['right', m.canvas_align_right],
    ['top', m.canvas_align_top],
    ['middle', m.canvas_align_middle],
    ['bottom', m.canvas_align_bottom],
  ];
  const arrangements: MenuAction[] = $derived([
    ...ALIGNMENTS.map(([by, label]) => ({
      id: `align-${by}`,
      label: label(),
      run: () => void whiteboard.align(by),
    })),
    {
      id: 'distribute-x',
      label: m.canvas_distribute_x(),
      separated: true,
      disabled: count < 3,
      run: () => void whiteboard.distribute('x'),
    },
    {
      id: 'distribute-y',
      label: m.canvas_distribute_y(),
      disabled: count < 3,
      run: () => void whiteboard.distribute('y'),
    },
  ]);

  /** The ends an arrow shows, one after another: `→`, `↔`, `—`. */
  function nextEnds(edge: DrawnEdge): Partial<DrawnEdge> {
    const { start, end } = arrowsOf(edge);
    if (start && end) return { fromEnd: 'none', toEnd: 'none' };
    return start || end
      ? { fromEnd: 'arrow', toEnd: 'arrow' }
      : { fromEnd: 'none', toEnd: 'arrow' };
  }
</script>

{#if canvas.writes && (items.length > 0 || edges.length > 0 || count > 1)}
  <div
    role="toolbar"
    aria-label={m.canvas_selection()}
    class="bar rounded-lg border bg-background/95 p-1 shadow-sm"
    data-testid="canvas-selection"
  >
    {#if tinted.length > 0 || edges.length > 0}
      <div class="swatches" role="group" aria-label={m.canvas_color()}>
        {#each CANVAS_COLORS as one (one)}
          <button
            type="button"
            class="swatch"
            style:background-color="var({tintToken(one)})"
            aria-label={tintName(one)}
            title={tintName(one)}
            aria-pressed={color === one}
            data-testid="canvas-color-{one}"
            onclick={() => void whiteboard.recolor(one)}
          ></button>
        {/each}
      </div>
    {/if}
    {#if onlyEdge}
      {@const [id, edge] = onlyEdge}
      {@const heads = arrowsOf(edge)}
      <IconButton
        label={m.canvas_edge_ends()}
        data-testid="canvas-edge-ends"
        onclick={() => void whiteboard.changeEdges(nextEnds)}
      >
        {#if heads.start && heads.end}
          <ArrowLeftRightIcon />
        {:else if heads.start || heads.end}
          <ArrowRightIcon />
        {:else}
          <MinusIcon />
        {/if}
      </IconButton>
      <IconButton
        label={m.canvas_edge_dashed()}
        aria-pressed={edge.dashed ?? false}
        class={edge.dashed ? 'bg-accent' : undefined}
        onclick={() => void whiteboard.changeEdges((one) => ({ dashed: !one.dashed }))}
      >
        <span class="dashes" aria-hidden="true"></span>
      </IconButton>
      <IconButton
        label={m.canvas_edge_label()}
        data-testid="canvas-edge-write"
        onclick={() => (whiteboard.editing = id)}
      >
        <PencilIcon />
      </IconButton>
    {/if}
    {#if onlyFrame && whiteboard.slides.length > 1}
      <IconButton
        label={m.canvas_slide_earlier()}
        disabled={slide === 0}
        onclick={() => void whiteboard.moveSlide(onlyFrame, -1)}
      >
        <ChevronUpIcon />
      </IconButton>
      <IconButton
        label={m.canvas_slide_later()}
        disabled={slide === whiteboard.slides.length - 1}
        onclick={() => void whiteboard.moveSlide(onlyFrame, 1)}
      >
        <ChevronDownIcon />
      </IconButton>
    {/if}
    {#if count === 2}
      <IconButton
        label={m.canvas_connect()}
        data-testid="canvas-connect"
        onclick={() => void whiteboard.connectSelected()}
      >
        <SplineIcon />
      </IconButton>
    {/if}
    {#if count > 1}
      <ActionMenu title={m.canvas_arrange()} actions={arrangements} side="top">
        {#snippet trigger(props)}
          <IconButton {...props} label={m.canvas_arrange()} data-testid="canvas-arrange">
            <AlignCenterIcon />
          </IconButton>
        {/snippet}
      </ActionMenu>
    {/if}
    {#if items.length > 0 || edges.length > 0}
      <IconButton
        label={m.canvas_remove()}
        data-testid="canvas-remove"
        onclick={() => void whiteboard.removeSelected()}
      >
        <Trash2Icon />
      </IconButton>
    {/if}
  </div>
{/if}

<style>
  .bar {
    position: absolute;
    bottom: 60px;
    left: 50%;
    display: flex;
    max-width: calc(100% - 1rem);
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 4px;
    translate: -50% 0;
  }
  .swatches {
    display: flex;
    gap: 2px;
  }
  .swatch {
    width: 26px;
    height: 26px;
    border: 1px solid color-mix(in oklab, var(--foreground) 25%, transparent);
    border-radius: 999px;
    background-clip: content-box;
    padding: 2px;
  }
  .swatch:focus-visible,
  .swatch[aria-pressed='true'] {
    outline: 2px solid var(--ring);
  }
  .dashes {
    width: 16px;
    border-top: 2px dashed currentColor;
  }
</style>
