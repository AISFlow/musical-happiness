<!--
  Offline SVG fallback diagram for `TripRouteMap.svelte`: draws stop pins, lodgings,
  Plan B marks, and route legs with pan/zoom without requiring WebGL or map tiles.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { midpointOf, pathOf, toScreen, type MapView } from '$lib/logic/trip-map.ts';
  import type { GeoPoint } from '$lib/state/trip-types.ts';

  import { circled, duration, km, type MapMark, type MapStop } from './trip-format.ts';
  import type { TripLegData } from './trip-map-pins.ts';

  interface Props {
    width: number;
    height: number;
    view: MapView;
    placed: readonly (MapStop & GeoPoint)[];
    numbers: ReadonlyMap<string, number>;
    lodgings: readonly MapMark[];
    planB: readonly MapMark[];
    legs: readonly TripLegData[];
    selected: string | undefined;
    empty: boolean;
    onSelect: (stopId: string) => void;
    onpointerdown: (event: PointerEvent) => void;
    onpointermove: (event: PointerEvent) => void;
    onpointerup: () => void;
    onwheel: (event: WheelEvent) => void;
  }

  let {
    width,
    height,
    view,
    placed,
    numbers,
    lodgings,
    planB,
    legs,
    selected,
    empty,
    onSelect,
    onpointerdown,
    onpointermove,
    onpointerup,
    onwheel,
  }: Props = $props();

  const chosen = $derived(placed.find((stop) => stop.id === selected));
  const at = (point: GeoPoint): { x: number; y: number } => toScreen(point, view, width, height);
</script>

<svg
  class="map-svg"
  {width}
  {height}
  role="group"
  aria-label={m.trip_route_map()}
  {onpointerdown}
  {onpointermove}
  {onpointerup}
  onpointercancel={onpointerup}
  {onwheel}
>
  {#if width > 0}
    {#each legs as leg (leg.id)}
      {@const points = leg.line.map(at)}
      {@const middle = midpointOf(points)}
      <path class="map-leg" d={pathOf(points)} data-mode={leg.stop.transitMode} />
      {#if typeof leg.stop.transitMinutes === 'number' || typeof leg.stop.distanceKm === 'number'}
        <g
          class="map-badge"
          transform={`translate(${middle.x.toFixed(1)} ${middle.y.toFixed(1)})`}
          data-testid="trip-map-leg"
        >
          <rect x="-38" y="-10" width="76" height="20" rx="10" />
          <text text-anchor="middle" dy="4">
            {[
              typeof leg.stop.transitMinutes === 'number' ? duration(leg.stop.transitMinutes) : '',
              typeof leg.stop.distanceKm === 'number' ? km(leg.stop.distanceKm) : '',
            ]
              .filter(Boolean)
              .join(' · ')}
          </text>
        </g>
      {/if}
    {/each}
    {#each planB as mark (mark.id)}
      {@const p = at(mark)}
      <text
        class="map-star"
        x={p.x}
        y={p.y}
        text-anchor="middle"
        dy="6"
        data-testid="trip-map-planb"
      >
        ★<title>{mark.title}</title>
      </text>
    {/each}
    {#each lodgings as mark (mark.id)}
      {@const p = at(mark)}
      <g
        class="map-lodging"
        transform={`translate(${p.x.toFixed(1)} ${p.y.toFixed(1)})`}
        data-testid="trip-map-lodging"
      >
        <title>{mark.title}</title>
        <rect x="-10" y="-10" width="20" height="20" rx="5" />
        <text text-anchor="middle" dy="4">H</text>
      </g>
    {/each}
    {#each placed as stop (stop.id)}
      {@const p = at(stop)}
      <g
        class="map-pin"
        data-pin={stop.id}
        data-selected={selected === stop.id ? '' : undefined}
        data-testid="trip-map-pin"
        transform={`translate(${p.x.toFixed(1)} ${p.y.toFixed(1)})`}
        role="button"
        tabindex="0"
        aria-label={`${circled(numbers.get(stop.id) ?? 0)} ${stop.title}`}
        aria-pressed={selected === stop.id}
        onclick={() => {
          onSelect(stop.id);
        }}
        onkeydown={(event: KeyboardEvent) => {
          if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            onSelect(stop.id);
          }
        }}
      >
        <circle class="pin-hit" r="22" />
        <circle class="pin-dot" r={selected === stop.id ? 15 : 12} />
        <text text-anchor="middle" dy="4">{numbers.get(stop.id) ?? ''}</text>
      </g>
    {/each}
    {#if chosen}
      {@const p = at(chosen)}
      <!--
        Drawn again over the pins beside it, and pressed where it is seen: its own stays in the
        order of the days, for the keys, and a pin beside it keeps the room around its dot.
      -->
      <g
        class="map-pin"
        data-pin={chosen.id}
        data-selected
        aria-hidden="true"
        transform={`translate(${p.x.toFixed(1)} ${p.y.toFixed(1)})`}
        onclick={() => {
          onSelect(chosen.id);
        }}
      >
        <circle class="pin-dot" r="15" />
        <text text-anchor="middle" dy="4">{numbers.get(chosen.id) ?? ''}</text>
      </g>
    {/if}
  {/if}
</svg>
{#if empty}
  <p class="map-empty">{m.trip_map_empty()}</p>
{/if}

<style>
  .map-svg {
    display: block;
    cursor: grab;
    user-select: none;
  }
  .map-leg {
    fill: none;
    stroke: var(--primary);
    stroke-width: 3;
    stroke-linecap: round;
    opacity: 0.75;
  }
  .map-leg[data-mode='walk'] {
    stroke-dasharray: 4 6;
  }
  .map-leg[data-mode='flight'],
  .map-leg[data-mode='ferry'] {
    stroke-dasharray: 10 6;
  }
  .map-badge rect {
    fill: var(--background);
    stroke: var(--border);
  }
  .map-badge text {
    fill: var(--foreground);
    font-size: 10px;
    font-variant-numeric: tabular-nums;
  }
  .map-pin {
    cursor: pointer;
    outline: none;
  }
  .pin-hit {
    fill: transparent;
  }
  .pin-dot {
    fill: var(--primary);
    stroke: var(--background);
    stroke-width: 2;
  }
  .map-pin[data-selected] .pin-dot {
    fill: var(--destructive);
  }
  .map-pin:focus-visible .pin-dot {
    stroke: var(--ring);
    stroke-width: 4;
  }
  .map-pin text {
    fill: var(--primary-foreground);
    font-size: 12px;
    font-weight: 600;
    pointer-events: none;
  }
  .map-star {
    fill: var(--option-yellow);
    font-size: 20px;
  }
  .map-lodging rect {
    fill: var(--secondary);
    stroke: var(--border);
    stroke-width: 1.5;
  }
  .map-lodging text {
    fill: var(--foreground);
    font-size: 11px;
    font-weight: 700;
    pointer-events: none;
  }
  .map-empty {
    position: absolute;
    inset-inline: 0;
    top: 40%;
    padding: 0 1rem;
    text-align: center;
    font-size: var(--text-sm);
    color: var(--muted-foreground);
  }
</style>
