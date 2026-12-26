<!--
  The knowledge graph drawn: an edge as a line (dashed for a card relation),
  a node as a dot as large as it is linked, colored by its kind, named where
  there is room or it is in question. Pointing at a node lights it and its
  neighbors and dims the rest, as a search does with what it finds (`found`),
  each match ringed; a press selects a node, a double press opens it.
  The plane moves under the pointer or a finger, zooms with the wheel or two
  fingers.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    panBy,
    Pressed,
    spanOf,
    wheelFactor,
    zoomAt,
    type Point,
    type Viewport,
    type ZoomRange,
  } from '$lib/logic/viewport.ts';
  import type { GraphFound } from '$lib/logic/graph-filter.ts';
  import type { GraphEdge, GraphNode } from '$lib/state/graph-types.ts';

  import { KIND_FILLS } from './graph.ts';
  import { neighborhood, nodeRadius } from './layout.ts';

  interface Props {
    graph: { readonly nodes: readonly GraphNode[]; readonly edges: readonly GraphEdge[] };
    /** What is searched for: what it names, and what is one link from it. */
    found?: GraphFound | undefined;
    positions: ReadonlyMap<string, Point>;
    viewport: Viewport;
    range: ZoomRange;
    selected: string | undefined;
    width: number;
    height: number;
    onLook: (viewport: Viewport) => void;
    onSelect: (node: GraphNode | undefined) => void;
    onOpen: (node: GraphNode) => void;
  }

  let {
    graph,
    found,
    positions,
    viewport,
    range,
    selected,
    width = $bindable(0),
    height = $bindable(0),
    onLook,
    onSelect,
    onOpen,
  }: Props = $props();

  let hovered = $state<string | undefined>();
  const byId = $derived(new Map(graph.nodes.map((node) => [node.id, node])));
  /** The node in question; one the graph has no longer dims nothing. */
  const focus = $derived([hovered, selected].find((id) => id !== undefined && byId.has(id)));
  const near = $derived(focus === undefined ? found?.near : neighborhood(graph.edges, focus));

  const pointers = new Pressed();
  let last: Point | undefined;
  let spread = 0;
  let moved = 0;

  function at(event: PointerEvent | WheelEvent, surface: Element): Point {
    const rect = surface.getBoundingClientRect();
    return { x: event.clientX - rect.left, y: event.clientY - rect.top };
  }

  function nodeOf(target: EventTarget | null): GraphNode | undefined {
    const id =
      target instanceof Element
        ? target.closest<SVGElement>('[data-node-id]')?.dataset.nodeId
        : undefined;
    return id === undefined ? undefined : byId.get(id);
  }

  /** The node under the pointer: of the target, unless the picture took the pointer before. */
  function nodeUnder(event: MouseEvent): GraphNode | undefined {
    const target = event.target;
    if (target instanceof Element && target !== event.currentTarget) return nodeOf(target);
    return nodeOf(document.elementFromPoint(event.clientX, event.clientY));
  }

  /**
   * The picture takes the pointer once it pans or pinches, not on the press: a press that
   * does not move picks the node under it.
   */
  function capture(event: PointerEvent): void {
    const surface = event.currentTarget as SVGSVGElement;
    if (!surface.hasPointerCapture(event.pointerId)) surface.setPointerCapture(event.pointerId);
  }

  function onpointerdown(event: PointerEvent): void {
    const surface = event.currentTarget as SVGSVGElement;
    pointers.set(event.pointerId, at(event, surface));
    const pair = pointers.pair();
    last = pointers.first();
    spread = pair ? spanOf(pair).distance : 0;
    moved = 0;
  }

  function onpointermove(event: PointerEvent): void {
    const surface = event.currentTarget as SVGSVGElement;
    if (!pointers.has(event.pointerId)) {
      if (event.pointerType === 'mouse') hovered = nodeOf(event.target)?.id;
      return;
    }
    const point = at(event, surface);
    pointers.set(event.pointerId, point);
    const pair = pointers.pair();
    if (pair) {
      capture(event);
      const { distance, middle } = spanOf(pair);
      if (spread > 0) onLook(zoomAt(viewport, distance / spread, middle, range));
      spread = distance;
      moved += 10;
      return;
    }
    if (last) {
      moved += Math.hypot(point.x - last.x, point.y - last.y);
      if (moved > 4) capture(event);
      onLook(panBy(viewport, point.x - last.x, point.y - last.y));
    }
    last = point;
  }

  function onpointerup(event: PointerEvent): void {
    pointers.delete(event.pointerId);
    last = pointers.first();
    if (pointers.size > 0 || moved > 4 || event.type === 'pointercancel') return;
    onSelect(nodeUnder(event));
  }

  function wheel(surface: SVGSVGElement) {
    const onWheel = (event: WheelEvent): void => {
      event.preventDefault();
      onLook(
        zoomAt(viewport, wheelFactor(event.deltaY, event.deltaMode), at(event, surface), range),
      );
    };
    surface.addEventListener('wheel', onWheel, { passive: false });
    return () => {
      surface.removeEventListener('wheel', onWheel);
    };
  }

  const MAX_LABEL_CHARS = 18;
  const VIEWPORT_MARGIN = 4;

  function isHub(kind: GraphNode['kind']): boolean {
    return kind === 'board' || kind === 'wiki' || kind === 'course' || kind === 'journal';
  }

  function isWideChar(code: number): boolean {
    return (
      (code >= 0x1100 && code <= 0x11ff) ||
      (code >= 0x2e80 && code <= 0xa4cf) ||
      (code >= 0xac00 && code <= 0xd7af) ||
      (code >= 0xf900 && code <= 0xfaff) ||
      (code >= 0xfe10 && code <= 0xfe6f) ||
      (code >= 0xff00 && code <= 0xff60) ||
      (code >= 0xffe0 && code <= 0xffe6) ||
      code >= 0x20000
    );
  }

  function charWidth(ch: string): number {
    const code = ch.codePointAt(0) ?? 0;
    if (isWideChar(code)) return 12.5;
    if (ch === 'W' || ch === 'M' || ch === 'O' || ch === 'G' || ch === 'Q') return 10.5;
    if (code >= 0x41 && code <= 0x5a) return 8.5;
    if (ch === 'w' || ch === 'm') return 9.5;
    return 7;
  }

  function labelWidth(text: string): number {
    let total = 0;
    for (const ch of text) {
      total += charWidth(ch);
    }
    return total + 14;
  }

  function truncateLabel(fullTitle: string, focused: boolean): string {
    if (focused) return fullTitle;
    const chars = Array.from(fullTitle);
    return chars.length > MAX_LABEL_CHARS
      ? `${chars.slice(0, MAX_LABEL_CHARS - 1).join('')}…`
      : fullTitle;
  }

  /** An edge of the node in question, or else of a match of the search. */
  function isLit({ sourceId, targetId }: GraphEdge): boolean {
    if (focus !== undefined) return sourceId === focus || targetId === focus;
    return Boolean(found?.matches.has(sourceId) || found?.matches.has(targetId));
  }

  function named(node: GraphNode): boolean {
    if (near) return near.has(node.id);
    return viewport.zoom >= 0.9 || node.degree >= 4 || isHub(node.kind);
  }

  interface PlacedLabel {
    text: string;
    dx: number;
  }

  /**
   * Visible screen-space labels, placed greedily by priority (focused node, matches of the
   * search, container hubs, then degree descending) while skipping unfocused labels
   * that would overlap an already-placed label or clip the viewport edges,
   * and clamping the focused label horizontally inside the viewport.
   */
  const placedLabels = $derived.by(() => {
    const candidates = graph.nodes.filter((node) => positions.has(node.id) && named(node));
    candidates.sort((a, b) => {
      const aFocus = a.id === focus ? 0 : 1;
      const bFocus = b.id === focus ? 0 : 1;
      if (aFocus !== bFocus) return aFocus - bFocus;
      const aFound = found?.matches.has(a.id) ? 0 : 1;
      const bFound = found?.matches.has(b.id) ? 0 : 1;
      if (aFound !== bFound) return aFound - bFound;
      const aHub = isHub(a.kind) ? 0 : 1;
      const bHub = isHub(b.kind) ? 0 : 1;
      if (aHub !== bHub) return aHub - bHub;
      if (a.degree !== b.degree) return b.degree - a.degree;
      return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
    });
    const entries: [string, PlacedLabel][] = [];
    const boxes: (readonly [number, number, number, number])[] = [];
    const hasBounds = width > VIEWPORT_MARGIN * 2 && height > VIEWPORT_MARGIN * 2;
    for (const node of candidates) {
      const place = positions.get(node.id);
      if (!place) continue;
      const focused = node.id === focus;
      const fullTitle = node.title || m['KanbanCard.untitled']();
      const text = truncateLabel(fullTitle, focused);
      const cx = viewport.x + place.x * viewport.zoom;
      const cy = viewport.y + (place.y + nodeRadius(node)) * viewport.zoom + 8;
      const halfW = labelWidth(text) / 2;
      let drawCx = cx;
      if (focused && hasBounds) {
        const minCx = VIEWPORT_MARGIN + halfW;
        const maxCx = width - VIEWPORT_MARGIN - halfW;
        drawCx = minCx <= maxCx ? Math.min(maxCx, Math.max(minCx, cx)) : width / 2;
      }
      const rect: readonly [number, number, number, number] = [
        drawCx - halfW,
        cy - 8,
        drawCx + halfW,
        cy + 8,
      ];
      if (!focused) {
        if (
          hasBounds &&
          (rect[0] < VIEWPORT_MARGIN ||
            rect[2] > width - VIEWPORT_MARGIN ||
            rect[1] < VIEWPORT_MARGIN ||
            rect[3] > height - VIEWPORT_MARGIN)
        ) {
          continue;
        }
        if (
          boxes.some(
            ([bx0, by0, bx1, by1]) =>
              rect[0] < bx1 && rect[2] > bx0 && rect[1] < by1 && rect[3] > by0,
          )
        ) {
          continue;
        }
      }
      boxes.push(rect);
      const dx = viewport.zoom > 0 ? (drawCx - cx) / viewport.zoom : 0;
      entries.push([node.id, { text, dx }]);
    }
    return new Map(entries);
  });
</script>

<svg
  role="img"
  aria-label={m.graph_picture({ nodes: graph.nodes.length, edges: graph.edges.length })}
  data-testid="graph-picture"
  class="h-full w-full touch-none select-none"
  bind:clientWidth={width}
  bind:clientHeight={height}
  {@attach wheel}
  {onpointerdown}
  {onpointermove}
  {onpointerup}
  onpointercancel={onpointerup}
  onpointerleave={() => {
    hovered = undefined;
  }}
  ondblclick={(event: MouseEvent) => {
    const node = nodeUnder(event);
    if (node) onOpen(node);
  }}
>
  <g transform="translate({viewport.x} {viewport.y}) scale({viewport.zoom})">
    <!-- Two relation properties may relate the same two cards in different ways: one edge each. -->
    {#each graph.edges as edge (`${edge.sourceId}>${edge.targetId}:${edge.kind}:${edge.relationKind ?? ''}`)}
      {@const from = positions.get(edge.sourceId)}
      {@const to = positions.get(edge.targetId)}
      {#if from && to}
        {@const lit = isLit(edge)}
        <line
          x1={from.x}
          y1={from.y}
          x2={to.x}
          y2={to.y}
          data-edge={`${edge.sourceId}>${edge.targetId}`}
          data-lit={lit ? '' : undefined}
          class="transition-opacity"
          style:stroke={lit ? 'var(--primary)' : 'var(--muted-foreground)'}
          style:opacity={lit ? 1 : near ? 0.1 : 0.4}
          stroke-width={(lit ? 2 : 1) / viewport.zoom}
          stroke-dasharray={edge.kind === 'card_relation'
            ? `${4 / viewport.zoom} ${3 / viewport.zoom}`
            : undefined}
        />
      {/if}
    {/each}
    {#each graph.nodes as node (node.id)}
      {@const place = positions.get(node.id)}
      {#if place}
        {@const radius = nodeRadius(node)}
        {@const fullTitle = node.title || m['KanbanCard.untitled']()}
        {@const label = placedLabels.get(node.id)}
        {@const matched = found?.matches.has(node.id) ?? false}
        <g
          transform="translate({place.x} {place.y})"
          data-node-id={node.id}
          data-testid="graph-node"
          data-kind={node.kind}
          data-dim={near && !near.has(node.id) ? '' : undefined}
          data-selected={node.id === selected ? '' : undefined}
          data-match={matched ? '' : undefined}
          class="cursor-pointer transition-opacity"
          style:opacity={near && !near.has(node.id) ? 0.2 : undefined}
        >
          <title>{fullTitle}</title>
          <circle
            r={radius}
            style:fill={KIND_FILLS[node.kind]}
            style:stroke={matched ? 'var(--primary)' : 'var(--foreground)'}
            stroke-opacity={matched || node.id === selected ? 1 : 0.5}
            stroke-width={(matched || node.id === selected ? 3 : 1) / viewport.zoom}
          />
          {#if label !== undefined}
            <text
              x={label.dx === 0 ? undefined : label.dx}
              y={radius + 12 / viewport.zoom}
              text-anchor="middle"
              style:fill="var(--foreground)"
              style:stroke="var(--background)"
              paint-order="stroke"
              font-size={12 / viewport.zoom}
              stroke-width={3 / viewport.zoom}
            >
              {label.text}
            </text>
          {/if}
        </g>
      {/if}
    {/each}
  </g>
</svg>
