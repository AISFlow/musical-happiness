<!--
  A view of a board as a plane without edges, drawn by Svelte Flow: its cards
  laid freely with the arrows of their relations (canvas.ts), and what is
  written and drawn beside them (canvas-items.ts): notes, frames, shapes,
  references to pages and papers, and arrows between any two of them.

  The plane moves under a finger or the pointer pressed on an empty place,
  and with the wheel; Ctrl or ⌘ with the wheel, two fingers apart or
  together, or the buttons zoom it; "Fit to screen" shows everything. An
  element dragged stays where it is dropped (canvas-state.svelte.ts writes
  it, undo takes it back); a card pressed and let go opens. Shift and a drag,
  or a drag once selecting is chosen, selects what lies within. Arrow keys
  move the element that has the focus, or the plane where none has it or the
  reader may move none, Enter opens it or writes in it, Space
  selects it and Delete takes it away, a card never; Tab to one out of sight
  moves the plane to show it. A double click on an empty place, or "Add
  card", makes a card there. Where the plane is looked at from is this
  device's, for the view: it opens there again (canvas-state.svelte.ts keeps
  it), and moves nobody else's.
-->
<script lang="ts">
  import '@xyflow/svelte/dist/style.css';
  import {
    Background,
    BackgroundVariant,
    ConnectionMode,
    MiniMap,
    SvelteFlow,
    type EdgeTypes,
    type Node,
    type NodeTypes,
    type OnConnectEnd,
  } from '@xyflow/svelte';
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { propertiesThatMeetFilterGroup } from '$lib/logic/filter.ts';
  import { panBy, toPlane, zoomAt, type Point, type Viewport } from '$lib/logic/viewport.ts';
  import type { BoardView, Card } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { newCardDraft } from '$lib/state/card-drafts.ts';
  import { whileHere } from '$lib/state/here.ts';

  import ArrowHeads from './ArrowHeads.svelte';
  import { allInSight, CANVAS_ZOOM, CARD_HEIGHT, CARD_WIDTH, inSight } from './canvas.ts';
  import { setCanvas, type CanvasContext } from './canvas-context.ts';
  import { CanvasState } from './canvas-state.svelte.ts';
  import CanvasControls from './CanvasControls.svelte';
  import CanvasPresentation from './CanvasPresentation.svelte';
  import CanvasToolbar from './CanvasToolbar.svelte';
  import CardNode from './CardNode.svelte';
  import { CitedPapers } from './cited-papers.svelte.ts';
  import EdgeLine from './EdgeLine.svelte';
  import FrameNode from './FrameNode.svelte';
  import { Presenting } from './presenting.svelte.ts';
  import ReferenceNode from './ReferenceNode.svelte';
  import SelectionBar from './SelectionBar.svelte';
  import ShapeNode from './ShapeNode.svelte';
  import StickyNode from './StickyNode.svelte';
  import { mapColor } from './tints.ts';
  import { GRID, KEY_WAYS, Whiteboard } from './whiteboard.svelte.ts';

  /** What every view of a board is given (BoardPage.svelte); a card opens over the canvas. */
  interface Props {
    board: BoardStore;
    view: BoardView;
    /** The cards the view shows: filtered and searched. */
    cards: readonly Card[];
    onOpenCard: (cardId: string) => void;
  }

  let { board, view, cards, onOpenCard }: Props = $props();

  const uid = $props.id();
  const nodeTypes: NodeTypes = {
    card: CardNode,
    sticky: StickyNode,
    frame: FrameNode,
    shape: ShapeNode,
    reference: ReferenceNode,
  };
  const edgeTypes: EdgeTypes = { line: EdgeLine };

  let root = $state<HTMLElement>();
  const canvas = new CanvasState(() => ({ board, view, cards }));
  const presenting = new Presenting(canvas, () => root);
  const writes = $derived(board.canEdit && !presenting.on);
  const use = $derived({ writes, reached: !presenting.on });
  const whiteboard = new Whiteboard(
    canvas,
    () => cards,
    () => use,
    uid,
  );
  // svelte-ignore state_referenced_locally (a canvas is made anew for each board)
  const papers = new CitedPapers(board.workspace);
  const context: CanvasContext = {
    whiteboard,
    papers,
    get board() {
      return board;
    },
    get view() {
      return view;
    },
    get writes() {
      return writes;
    },
    openCard: (cardId) => {
      onOpenCard(cardId);
    },
  };
  setCanvas(context);

  let width = $state(0);
  let height = $state(0);
  let marquee = $state(false);
  /** Whether the reader asked for the map, or not; until then a wide canvas shows it. */
  let mapAsked = $state<boolean | undefined>();
  const map = $derived(mapAsked ?? width >= 900);
  const shown = $derived(canvas.viewport ?? { x: 0, y: 0, zoom: 1 });

  /** Svelte Flow holds no elements: what it does to them it tells (`onnodeschange`). */
  const toldBelow = () => undefined;
  /** The room the tools take at the top and at the bottom, where nothing is fitted. */
  const TOOLS = 56;
  /** How far an arrow key moves the plane, in pixels of the screen; with Shift, four times that. */
  const PAN_STEP = 60;

  // A view seen for the first time shows all of it, once the screen is measured.
  $effect(() => {
    if (canvas.viewport !== undefined || width === 0 || height === 0) return;
    untrack(() => {
      fit(false);
    });
  });

  $effect(() => papers.follow());

  // What was moved is written before the view goes.
  $effect(() => () => {
    if (sightFrame !== undefined) cancelAnimationFrame(sightFrame);
    canvas.close();
  });

  function fit(keep = true): void {
    canvas.look(allInSight(whiteboard.boxes, width, height, TOOLS), keep);
  }

  /** Svelte Flow moved the plane; shown to others or to a room, it is nobody's way of looking. */
  function looked(next: Viewport): void {
    canvas.look(next, !presenting.on);
  }

  function zoomBy(factor: number): void {
    canvas.look(zoomAt(shown, factor, { x: width / 2, y: height / 2 }, CANVAS_ZOOM));
  }

  /** The point of the plane in the middle of the screen. */
  function middle(): Point {
    return toPlane(shown, { x: width / 2, y: height / 2 });
  }

  /**
   * A card made around `point` of the plane: it gets what the view's filter asks for, is put
   * there, and opens, for a reader still on this board once both are answered. One who
   * left meanwhile finds it placed all the same, and stays where they went.
   */
  async function addCard(point: Point): Promise<void> {
    // Kept, as the canvas keeps them: the props may name another board once the reader left.
    const on = board;
    const into = view;
    if (!on.board || !on.canEdit) return;
    const properties = propertiesThatMeetFilterGroup(
      into.fields.filter,
      on.board.cardProperties,
      on.workspace.me?.id,
    );
    const card = await whileHere(on, async () => {
      const made = await on.createCard(await newCardDraft(on, into, properties));
      const corner = { x: point.x - CARD_WIDTH / 2, y: point.y - CARD_HEIGHT / 2 };
      if (made) await canvas.place(made.id, corner);
      return made;
    });
    if (card) onOpenCard(card.id);
  }

  /** The name of the element or the arrow `target` is of. */
  function idOf(target: EventTarget | null): string | undefined {
    if (!(target instanceof Element)) return undefined;
    const of = target.closest('.svelte-flow__node, .svelte-flow__edge');
    return of?.getAttribute('data-id') ?? undefined;
  }

  function ondblclick(event: MouseEvent & { currentTarget: HTMLElement }): void {
    const { target, currentTarget, clientX, clientY } = event;
    if (!writes || !(target instanceof Element)) return;
    const edgeId = target.closest('.svelte-flow__edge')?.getAttribute('data-id');
    if (edgeId && canvas.edges.some(([id]) => id === edgeId)) whiteboard.editing = edgeId;
    if (!target.classList.contains('svelte-flow__pane')) return;
    const rect = currentTarget.getBoundingClientRect();
    void addCard(toPlane(shown, { x: clientX - rect.left, y: clientY - rect.top }));
  }

  /** An arrow let go over an element, and on none of its handles, leads to that element. */
  const onconnectend: OnConnectEnd = (event, { isValid, fromNode }) => {
    if (isValid || !fromNode) return;
    const { clientX, clientY } =
      'changedTouches' in event ? (event.changedTouches[0] ?? {}) : event;
    if (clientX === undefined || clientY === undefined) return;
    const to = idOf(document.elementFromPoint(clientX, clientY));
    if (to && whiteboard.boxes.has(to)) void whiteboard.connect(fromNode.id, to);
  };

  /**
   * The surface itself never scrolls: the plane moves. Where the browser scrolled it to bring
   * an element into sight (Tab moved the focus there), that becomes a move of the plane and the
   * surface goes back, so that what is drawn from the viewport stays where it is shown.
   */
  function unscroll(surface: HTMLElement): void {
    const { scrollLeft, scrollTop } = surface;
    if (scrollLeft === 0 && scrollTop === 0) return;
    surface.scrollLeft = 0;
    surface.scrollTop = 0;
    canvas.look(panBy(shown, -scrollLeft, -scrollTop), !presenting.on);
  }

  /** The frame in which an element the keys focused is brought into sight. */
  let sightFrame: number | undefined;

  /**
   * An element the keys focus is brought into sight once the browser has done what it does: it
   * scrolls the surface only where it can, towards the right and the bottom. One the pointer
   * pressed is left where it is: it may be about to be dragged.
   */
  function onfocusin(event: FocusEvent & { currentTarget: HTMLElement }): void {
    const { target, currentTarget: surface } = event;
    const id = idOf(target);
    if (!id || !(target instanceof Element) || !target.matches(':focus-visible')) return;
    if (sightFrame !== undefined) cancelAnimationFrame(sightFrame);
    sightFrame = requestAnimationFrame(() => {
      sightFrame = undefined;
      keepInSight(surface, id);
    });
  }

  function keepInSight(surface: HTMLElement, id: string): void {
    unscroll(surface);
    const box = whiteboard.boxes.get(id);
    const next = box && inSight(shown, box, width, height);
    if (next && next !== shown) canvas.look(next);
  }

  /** Opens the element `id` of `target`, or lets its words be written. */
  function enter(id: string, target: Element): void {
    if (canvas.laid.has(id)) onOpenCard(id);
    else if (canvas.items[id]?.kind === 'reference') {
      target.querySelector<HTMLElement>('[data-canvas-open]')?.click();
    } else if (writes) whiteboard.editing = id;
  }

  function onkeydown(event: KeyboardEvent & { currentTarget: HTMLElement }): void {
    const { target, currentTarget: surface, key } = event;
    if (!(target instanceof Element) || event.altKey || event.ctrlKey || event.metaKey) return;
    const id = idOf(target);
    if (!id && target !== surface) return;
    const by = KEY_WAYS[key];
    const moved = id && whiteboard.boxes.has(id) ? id : [...whiteboard.selectedBoxes.keys()][0];
    if (by && writes && moved) whiteboard.nudge(moved, by, event.shiftKey);
    else if (by && !presenting.on) {
      const step = -PAN_STEP * (event.shiftKey ? 4 : 1);
      canvas.look(panBy(shown, by.x * step, by.y * step));
    }
    // A button within an element is pressed by its own keys.
    else if (id && key === 'Enter' && !(target instanceof HTMLButtonElement)) enter(id, target);
    else if (id && key === ' ' && writes && !(target instanceof HTMLButtonElement)) {
      whiteboard.toggle(id);
    } else if (writes && (key === 'Delete' || key === 'Backspace')) {
      if (id && !whiteboard.selected.has(id)) whiteboard.selectOnly([id]);
      void whiteboard.removeSelected();
      surface.focus({ preventScroll: true });
    } else if (key === 'Escape' && whiteboard.selected.size > 0) whiteboard.selected.clear();
    else return;
    event.preventDefault();
  }

  function present(): void {
    whiteboard.selected.clear();
    whiteboard.editing = undefined;
    presenting.start();
  }

  const dots = $derived(
    [
      whiteboard.snaps
        ? 'background-image: none'
        : 'background-image: radial-gradient(var(--border) 1px, transparent 1px)',
      `background-size: ${String(GRID * shown.zoom)}px ${String(GRID * shown.zoom)}px`,
      `background-position: ${String(shown.x)}px ${String(shown.y)}px`,
    ].join('; '),
  );
</script>

<div
  bind:this={root}
  bind:clientWidth={width}
  bind:clientHeight={height}
  class={['canvas relative h-full overflow-hidden', presenting.on && 'presenting']}
  role={presenting.on ? 'dialog' : undefined}
  aria-modal={presenting.on || undefined}
  aria-label={presenting.on ? m.canvas_present() : undefined}
  data-testid="canvas"
  onfullscreenchange={presenting.fullscreenChanged}
  {@attach presenting.on && presenting.cover}
>
  <SvelteFlow
    bind:nodes={() => whiteboard.nodes, toldBelow}
    bind:edges={() => whiteboard.edges, toldBelow}
    bind:viewport={() => shown, looked}
    onnodeschange={(changes) => {
      whiteboard.nodesChanged(changes);
    }}
    onnodedragstart={whiteboard.dragBegan}
    onselectiondragstart={whiteboard.dragBegan}
    onedgeschange={(changes) => {
      whiteboard.edgesChanged(changes);
    }}
    onconnect={({ source, target }) => void whiteboard.connect(source, target)}
    {onconnectend}
    {nodeTypes}
    {edgeTypes}
    minZoom={presenting.zoom.min}
    maxZoom={presenting.zoom.max}
    connectionMode={ConnectionMode.Loose}
    connectionRadius={32}
    nodeDragThreshold={4}
    paneDragThreshold={4}
    snapGrid={whiteboard.snaps ? [GRID, GRID] : undefined}
    nodesDraggable={!presenting.on}
    nodesConnectable={writes}
    elementsSelectable={writes}
    panOnDrag={!presenting.on && !marquee}
    selectionOnDrag={writes && marquee}
    panOnScroll={!presenting.on}
    panOnScrollSpeed={1}
    zoomOnScroll={!presenting.on}
    zoomOnPinch={!presenting.on}
    zoomOnDoubleClick={false}
    deleteKey={[]}
    disableKeyboardA11y
    autoPanOnNodeFocus={false}
    elevateNodesOnSelect={false}
    zIndexMode="manual"
    aria-label={m.canvas_picture({ count: cards.length })}
    aria-describedby="{uid}-hint"
    tabindex={presenting.on ? -1 : 0}
    data-testid="canvas-surface"
    data-zoom={shown.zoom}
    style={dots}
    onscroll={(event: Event & { currentTarget: HTMLElement }) => {
      unscroll(event.currentTarget);
    }}
    onselectionend={() => root?.querySelector<HTMLElement>('.svelte-flow')?.focus()}
    {ondblclick}
    {onfocusin}
    {onkeydown}
  >
    <ArrowHeads viewId={view.id} />
    {#if whiteboard.snaps}
      <Background variant={BackgroundVariant.Lines} gap={GRID} />
    {/if}
    {#if presenting.on}
      <CanvasPresentation slides={whiteboard.slides} {width} {height} onEnd={presenting.end} />
    {:else}
      {#if map}
        <MiniMap
          ariaLabel={m.canvas_map()}
          nodeColor={(node: Node) => mapColor(canvas.items[node.id])}
          width={Math.min(200, width / 3)}
          height={120}
          data-testid="canvas-minimap"
        />
      {/if}
      <CanvasControls
        zoom={shown.zoom}
        narrow={width < 480}
        onZoom={zoomBy}
        onFit={() => {
          fit();
        }}
      />
    {/if}
  </SvelteFlow>
  {#if whiteboard.boxes.size === 0}
    <p
      class="pointer-events-none absolute inset-0 grid place-items-center p-6 text-center text-muted-foreground"
    >
      {m.canvas_empty()}
    </p>
  {/if}
  <p id="{uid}-hint" class="sr-only">
    {board.canEdit ? m.canvas_hint() : m.canvas_view_only()}
    {m.canvas_pan_hint()}
  </p>
  <p id="{uid}-card-hint" class="sr-only">
    {board.canEdit ? m.canvas_card_hint() : m.canvas_card_open_hint()}
  </p>
  <p id="{uid}-item-hint" class="sr-only">{m.canvas_item_hint()}</p>
  <!-- Kept while the frames are shown: the button that shows them has the focus again after. -->
  <div style:display={presenting.on ? 'none' : 'contents'}>
    <CanvasToolbar
      bind:marquee
      bind:map={() => map, (next: boolean) => (mapAsked = next)}
      {middle}
      onAddCard={() => void addCard(middle())}
      onPresent={present}
      onLaidOut={() => {
        fit();
      }}
    />
    <SelectionBar />
  </div>
</div>

<style>
  .canvas {
    --xy-background-color: transparent;
    --xy-background-pattern-color: var(--border);
    --xy-connectionline-stroke: var(--primary);
    --xy-connectionline-stroke-width: 2;
    --xy-handle-background-color: var(--background);
    --xy-handle-border-color: var(--primary);
    --xy-resize-background-color: var(--primary);
    --xy-selection-background-color: color-mix(in oklab, var(--primary) 10%, transparent);
    --xy-selection-border: 1px dashed var(--primary);
    --xy-minimap-background-color: var(--card);
    --xy-minimap-mask-background-color: color-mix(in oklab, var(--muted) 65%, transparent);
    --xy-attribution-background-color: transparent;
  }
  .canvas :global(.svelte-flow) {
    color-scheme: inherit;
    outline: none;
    user-select: none;
  }
  .canvas :global(.svelte-flow:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  .canvas :global(.svelte-flow__node:focus-visible),
  .canvas :global(.svelte-flow__edge-label:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
    border-radius: 8px;
  }
  .canvas :global(.svelte-flow__edge:focus-visible .svelte-flow__edge-path) {
    stroke: var(--ring);
    stroke-width: 4;
  }
  .canvas :global(.svelte-flow__handle) {
    width: 12px;
    height: 12px;
    border-width: 2px;
    opacity: 0;
  }
  .canvas :global(.svelte-flow__node:hover .svelte-flow__handle.connectable),
  .canvas :global(.svelte-flow__node.selected .svelte-flow__handle.connectable),
  .canvas :global(.svelte-flow__handle.connectingfrom),
  .canvas :global(.svelte-flow__handle.connectingto) {
    opacity: 1;
  }
  .canvas :global(.svelte-flow__minimap) {
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: 8px;
  }
  .canvas :global(.canvas-controls) {
    display: flex;
    align-items: center;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--background);
    padding: 2px;
  }
  .presenting {
    background: var(--background);
  }
  .presenting:not(:fullscreen) {
    position: fixed;
    inset: 0;
    z-index: 60;
    height: auto;
  }
  .presenting :global(.svelte-flow__renderer *) {
    pointer-events: none !important;
  }
</style>
