<!--
  Route calculator between two geocoded stops (`computeTripRoute`). Mounted
  ONLY when `trip.settings.allowExternalGeo` is enabled and the trip has at
  least two geocoded places.
-->
<script lang="ts">
  import RouteIcon from '@lucide/svelte/icons/route';
  import { onDestroy, untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { TripComputeRouteResponse, TripTransitMode } from '$lib/state/trip-types.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { duration, km, modeName } from './trip-format.ts';
  import { tripGeoProblem } from './trip-geo-words.ts';

  export interface RoutePlaceOption {
    readonly id: string;
    readonly label: string;
    readonly lat: number;
    readonly lng: number;
  }

  interface Props {
    edit: TripStore;
    places: readonly RoutePlaceOption[];
  }

  const MODES: readonly TripTransitMode[] = ['transit', 'walk', 'drive', 'ferry', 'flight'];

  let { edit, places }: Props = $props();

  const uid = $props.id();
  const defaultOrigin = $derived(places[0]?.id ?? '');
  const defaultDest = $derived(places[1]?.id ?? '');

  let originId = $derived(defaultOrigin);
  let destId = $derived(defaultDest);
  let transitMode = $state<TripTransitMode>('transit');
  let computing = $state(false);
  let pendingKey = $state('');
  let result = $state.raw<{ key: string; route: TripComputeRouteResponse } | undefined>(undefined);
  let errorState = $state.raw<{ key: string; message: string } | undefined>(undefined);
  let seq = 0;
  let alive = true;

  onDestroy(() => {
    alive = false;
    seq += 1;
  });

  const origin = $derived(places.find((one) => one.id === originId));
  const destination = $derived(places.find((one) => one.id === destId));
  const routeKey = $derived(
    origin && destination
      ? `${origin.id}:${origin.lat},${origin.lng}->${destination.id}:${destination.lat},${destination.lng}|${transitMode}`
      : '',
  );
  const canCompute = $derived(
    !computing && origin !== undefined && destination !== undefined && origin.id !== destination.id,
  );
  const shownResult = $derived(result?.key === routeKey ? result.route : undefined);
  const shownError = $derived(errorState?.key === routeKey ? errorState.message : '');

  $effect(() => {
    const key = routeKey;
    untrack(() => {
      if (pendingKey !== '' && pendingKey !== key) {
        seq += 1;
        computing = false;
        pendingKey = '';
      }
      if (result && result.key !== key) result = undefined;
      if (errorState && errorState.key !== key) errorState = undefined;
    });
  });

  async function compute(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!canCompute || !origin || !destination) return;
    const key = routeKey;
    const from = { lat: origin.lat, lng: origin.lng };
    const to = { lat: destination.lat, lng: destination.lng };
    const mode = transitMode;
    const turn = ++seq;
    computing = true;
    pendingKey = key;
    result = undefined;
    errorState = undefined;
    try {
      const api = await edit.api();
      const computed = await api.computeRoute(edit.workspaceId, edit.tripId, from, to, mode);
      if (!alive || turn !== seq || routeKey !== key) return;
      result = { key, route: computed };
    } catch (error: unknown) {
      if (!alive || turn !== seq || routeKey !== key) return;
      result = undefined;
      errorState = { key, message: tripGeoProblem(error, m.trip_geo_route_failed) };
    } finally {
      if (alive && turn === seq) {
        computing = false;
        pendingKey = '';
      }
    }
  }
</script>

<form
  class="grid grid-cols-1 gap-2 rounded-lg border border-border bg-card p-3"
  data-testid="trip-geo-route"
  onsubmit={(event) => void compute(event)}
>
  <p class="text-xs font-medium text-muted-foreground">{m.trip_geo_route_title()}</p>
  <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
    <select
      aria-label={m.trip_geo_route_origin()}
      bind:value={originId}
      data-testid="trip-geo-route-from"
      class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-xs roomy:min-h-touch"
    >
      {#each places as place (place.id)}
        <option value={place.id}>{place.label}</option>
      {/each}
    </select>
    <select
      aria-label={m.trip_geo_route_destination()}
      bind:value={destId}
      data-testid="trip-geo-route-to"
      class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-xs roomy:min-h-touch"
    >
      {#each places as place (place.id)}
        <option value={place.id}>{place.label}</option>
      {/each}
    </select>
  </div>
  <div class="flex flex-wrap items-center gap-2">
    <select
      id={`${uid}-mode`}
      aria-label={m.trip_geo_route_mode()}
      bind:value={transitMode}
      data-testid="trip-geo-route-mode"
      class="min-h-9 w-full min-w-0 flex-1 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-xs roomy:min-h-touch"
    >
      {#each MODES as mode (mode)}
        <option value={mode}>{modeName(mode)}</option>
      {/each}
    </select>
    <Button
      type="submit"
      size="sm"
      variant="outline"
      class="shrink-0 roomy:min-h-touch"
      disabled={!canCompute}
      data-testid="trip-geo-route-submit"
    >
      <RouteIcon class="size-4" aria-hidden="true" />
      <span>{computing ? m.app_loading() : m.trip_geo_route_submit()}</span>
    </Button>
  </div>
  {#if shownResult}
    <p
      class="text-xs text-foreground tabular-nums"
      role="status"
      data-testid="trip-geo-route-result"
    >
      {km(shownResult.distanceKm)} · {duration(shownResult.transitMinutes)} · {shownResult.source ===
      'google_routes'
        ? m.trip_geo_route_source_map()
        : m.trip_geo_route_source_estimate()}
    </p>
  {/if}
  {#if shownError}
    <p class="text-xs text-destructive" role="alert" data-testid="trip-geo-route-error">
      {shownError}
    </p>
  {/if}
</form>
