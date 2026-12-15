<!--
  Place search (`searchTripPlaces`) and map-link/coordinate parsing
  (`parseTripLocation`) for a trip. Mounted ONLY when `trip.settings.allowExternalGeo`
  is enabled; without it, nothing is offered and nothing is sent out.
-->
<script lang="ts">
  import Link2Icon from '@lucide/svelte/icons/link-2';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import SearchIcon from '@lucide/svelte/icons/search';
  import { onDestroy } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type {
    TripGeoStatus,
    TripParsedLocation,
    TripPlaceCandidate,
  } from '$lib/state/trip-types.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { placeMarkdown, tripGeoProblem } from './trip-geo-words.ts';

  interface Props {
    edit: TripStore;
    geoStatus?: TripGeoStatus | undefined;
    /** Inserts a Markdown place link into the active trip note; undefined when read-only. */
    onInsertPlace?: ((markdown: string) => Promise<boolean> | boolean) | undefined;
  }

  let { edit, geoStatus, onInsertPlace }: Props = $props();

  const uid = $props.id();
  const searchAllowed = $derived(geoStatus ? geoStatus.externalGeoAllowed : true);

  let searchQuery = $state('');
  let searching = $state(false);
  let searchRan = $state(false);
  let searchedFor = $state('');
  let searchResults = $state.raw<TripPlaceCandidate[]>([]);
  let searchError = $state('');
  let searchSeq = 0;
  let searchAbort: AbortController | undefined;

  let parseInput = $state('');
  let parsing = $state(false);
  let parsed = $state.raw<TripParsedLocation | undefined>(undefined);
  let parsedFor = $state('');
  let parseError = $state('');
  let parseSeq = 0;

  let insertedNotice = $state('');
  let insertError = $state('');
  let insertSeq = 0;
  let alive = true;

  const searchMatchesInput = $derived(
    !searching && !searchError && searchedFor !== '' && searchedFor === searchQuery.trim(),
  );
  const activeParsed = $derived(
    !parsing && !parseError && parsed && parsedFor === parseInput.trim() ? parsed : undefined,
  );

  function resetSearch(): void {
    searchSeq += 1;
    searchAbort?.abort();
    searchAbort = undefined;
    searching = false;
    searchRan = false;
    searchedFor = '';
    searchResults = [];
    searchError = '';
    insertedNotice = '';
    insertError = '';
  }

  function resetParse(): void {
    parseSeq += 1;
    parsing = false;
    parsed = undefined;
    parsedFor = '';
    parseError = '';
    insertedNotice = '';
    insertError = '';
  }

  onDestroy(() => {
    alive = false;
    searchSeq += 1;
    parseSeq += 1;
    insertSeq += 1;
    searchAbort?.abort();
  });

  async function runSearch(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const query = searchQuery.trim();
    if (!searchAllowed || searching || query === '') return;
    const turn = ++searchSeq;
    searchAbort?.abort();
    const stop = (searchAbort = new AbortController());
    searching = true;
    searchRan = false;
    searchedFor = '';
    searchResults = [];
    searchError = '';
    insertedNotice = '';
    insertError = '';
    try {
      const api = await edit.api();
      const found = await api.searchPlaces(edit.workspaceId, edit.tripId, query, stop.signal);
      if (!alive || turn !== searchSeq || searchQuery.trim() !== query) return;
      searchResults = found;
      searchedFor = query;
      searchRan = true;
    } catch (error: unknown) {
      if (!alive || turn !== searchSeq || stop.signal.aborted || searchQuery.trim() !== query) {
        return;
      }
      searchResults = [];
      searchedFor = '';
      searchRan = false;
      searchError = tripGeoProblem(error, m.trip_geo_search_failed);
    } finally {
      if (alive && turn === searchSeq) {
        searching = false;
        searchAbort = undefined;
      }
    }
  }

  async function runParse(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const text = parseInput.trim();
    if (parsing || text === '') return;
    const turn = ++parseSeq;
    parsing = true;
    parsed = undefined;
    parsedFor = '';
    parseError = '';
    insertedNotice = '';
    insertError = '';
    try {
      const api = await edit.api();
      const found = await api.parseLocation(edit.workspaceId, edit.tripId, text);
      if (!alive || turn !== parseSeq || parseInput.trim() !== text) return;
      parsed = found;
      parsedFor = text;
    } catch (error: unknown) {
      if (!alive || turn !== parseSeq || parseInput.trim() !== text) return;
      parsed = undefined;
      parsedFor = '';
      parseError = tripGeoProblem(error, m.trip_geo_parse_invalid);
    } finally {
      if (alive && turn === parseSeq) parsing = false;
    }
  }

  async function insertPlace(label: string, lat: number, lng: number): Promise<void> {
    if (!onInsertPlace) return;
    const turn = ++insertSeq;
    insertedNotice = '';
    insertError = '';
    try {
      const ok = await onInsertPlace(placeMarkdown(label, lat, lng));
      if (!alive || turn !== insertSeq) return;
      if (ok) {
        insertedNotice = m.trip_geo_inserted({
          place: label || `${lat.toFixed(4)}, ${lng.toFixed(4)}`,
        });
      } else {
        insertError = m.trip_geo_insert_failed();
      }
    } catch {
      if (!alive || turn !== insertSeq) return;
      insertError = m.trip_geo_insert_failed();
    }
  }
</script>

<div
  class="grid grid-cols-1 gap-3 rounded-lg border border-border bg-card p-3"
  data-testid="trip-geo-places"
>
  <form class="grid grid-cols-1 gap-2" onsubmit={(event) => void runSearch(event)}>
    <label for={`${uid}-search`} class="text-xs font-medium text-muted-foreground">
      {m.trip_geo_search_label()}
    </label>
    <div class="flex flex-wrap items-center gap-2">
      <Input
        id={`${uid}-search`}
        bind:value={searchQuery}
        maxlength={500}
        placeholder={m.trip_geo_search_placeholder()}
        disabled={!searchAllowed}
        data-testid="trip-geo-search-input"
        class="w-auto min-w-36 flex-1 roomy:h-touch roomy:text-base"
        oninput={resetSearch}
      />
      <Button
        type="submit"
        size="sm"
        variant="outline"
        class="shrink-0 roomy:min-h-touch"
        disabled={!searchAllowed || searching || searchQuery.trim() === ''}
        data-testid="trip-geo-search-submit"
      >
        <SearchIcon class="size-4" aria-hidden="true" />
        <span>{searching ? m.app_loading() : m.trip_geo_search_submit()}</span>
      </Button>
    </div>
    {#if !searchAllowed}
      <p class="text-xs text-muted-foreground" data-testid="trip-geo-search-unset">
        {m.trip_external_geo_unset()}
      </p>
    {/if}
    {#if searchError}
      <p class="text-xs text-destructive" role="alert" data-testid="trip-geo-search-error">
        {searchError}
      </p>
    {/if}
    {#if searchMatchesInput && searchRan && searchResults.length === 0}
      <p class="text-xs text-muted-foreground" data-testid="trip-geo-search-empty">
        {m.trip_geo_search_empty()}
      </p>
    {:else if searchMatchesInput && searchResults.length > 0}
      <ul class="grid grid-cols-1 gap-1.5" data-testid="trip-geo-search-results">
        {#each searchResults as place, index (`${place.googlePlaceId}:${index}`)}
          <li
            class="flex min-w-0 flex-wrap items-start justify-between gap-2 rounded-md border bg-background p-2"
          >
            <div class="min-w-0 flex-1">
              <p class="truncate text-xs font-medium text-foreground">{place.title}</p>
              {#if place.formattedAddress}
                <p class="truncate text-xs text-muted-foreground">{place.formattedAddress}</p>
              {/if}
              <p class="text-xs text-muted-foreground tabular-nums">
                {place.lat.toFixed(4)}, {place.lng.toFixed(4)}
              </p>
            </div>
            {#if onInsertPlace}
              <Button
                type="button"
                size="sm"
                variant="outline"
                class="shrink-0 roomy:min-h-touch"
                data-testid="trip-geo-search-insert"
                onclick={() => void insertPlace(place.title, place.lat, place.lng)}
              >
                <PlusIcon class="size-3.5" aria-hidden="true" />
                <span>{m.trip_geo_add_to_note()}</span>
              </Button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </form>

  <form class="grid grid-cols-1 gap-2 border-t pt-3" onsubmit={(event) => void runParse(event)}>
    <label for={`${uid}-parse`} class="text-xs font-medium text-muted-foreground">
      {m.trip_geo_parse_label()}
    </label>
    <div class="flex flex-wrap items-center gap-2">
      <Input
        id={`${uid}-parse`}
        inputmode="url"
        maxlength={500}
        bind:value={parseInput}
        placeholder="https://maps.google.com/… · 35.6586, 139.7454"
        data-testid="trip-geo-parse-input"
        class="w-auto min-w-36 flex-1 roomy:h-touch roomy:text-base"
        oninput={resetParse}
      />
      <Button
        type="submit"
        size="sm"
        variant="outline"
        class="shrink-0 roomy:min-h-touch"
        disabled={parsing || parseInput.trim() === ''}
        data-testid="trip-geo-parse-submit"
      >
        <Link2Icon class="size-4" aria-hidden="true" />
        <span>{parsing ? m.app_loading() : m.trip_geo_parse_submit()}</span>
      </Button>
    </div>
    {#if parseError}
      <p class="text-xs text-destructive" role="alert" data-testid="trip-geo-parse-error">
        {parseError}
      </p>
    {/if}
    {#if activeParsed}
      {@const found = activeParsed}
      <div
        class="flex flex-wrap items-center justify-between gap-2 rounded-md border bg-background p-2 text-xs"
        data-testid="trip-geo-parse-result"
      >
        <span class="min-w-0 flex-1 tabular-nums">
          {found.lat.toFixed(4)}, {found.lng.toFixed(4)}{found.label ? ` · ${found.label}` : ''}
        </span>
        {#if onInsertPlace}
          <Button
            type="button"
            size="sm"
            variant="outline"
            class="shrink-0 roomy:min-h-touch"
            data-testid="trip-geo-parse-insert"
            onclick={() => void insertPlace(found.label ?? '', found.lat, found.lng)}
          >
            <PlusIcon class="size-3.5" aria-hidden="true" />
            <span>{m.trip_geo_add_to_note()}</span>
          </Button>
        {/if}
      </div>
    {/if}
  </form>

  {#if insertedNotice}
    <p class="text-xs text-muted-foreground" role="status" data-testid="trip-geo-inserted">
      {insertedNotice}
    </p>
  {/if}
  {#if insertError}
    <p class="text-xs text-destructive" role="alert" data-testid="trip-geo-insert-error">
      {insertError}
    </p>
  {/if}
</div>
