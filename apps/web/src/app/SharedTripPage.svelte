<!--
  A trip read by its public link, without signing in (a companion's phone):
  the same notes, map and money, the notes as they were read, and the receipts
  in the file viewer; nothing to change. The server does not tell a
  reader by the link of changes, so the trip is read again when the page
  comes back into view and every minute while it is shown.
  Fetched as its own chunk the first time a shared trip is opened.
-->
<script lang="ts">
  import { tripFiles } from '$lib/features/trip/trip-files.ts';
  import { shownOf, type TripShown, type TripTabName } from '$lib/features/trip/trip-format.ts';
  import TripScreen from '$lib/features/trip/TripScreen.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError, type Backend, type MapBasemapConfig } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';

  import NotFound from './NotFound.svelte';
  import type { Router } from './router.svelte.ts';

  interface Props {
    backend: Backend;
    containerId: string;
    locale: string;
    router: Router;
  }

  let { backend, containerId, locale, router }: Props = $props();

  let trip = $state.raw<TripShown | undefined>(undefined);
  let basemap = $state<MapBasemapConfig | undefined>(undefined);
  let status = $state<'loading' | 'ready' | 'missing' | 'failed'>('loading');
  let tab = $state<TripTabName>('notes');
  let chosen = $state<string | undefined>(undefined);
  const noteId = $derived(
    trip?.notes.some((note) => note.id === chosen) ? chosen : trip?.notes[0]?.id,
  );
  const files = $derived(tripFiles(backend, containerId, m.trip_voucher()));
  let reading: AbortController | undefined;

  async function load(): Promise<void> {
    if (!backend.sharedTrip) {
      status = 'missing';
      return;
    }
    reading?.abort();
    const mine = new AbortController();
    reading = mine;
    try {
      const read = await backend.sharedTrip(mine.signal);
      if (mine.signal.aborted) return;
      trip = shownOf(read);
      status = 'ready';
    } catch (error) {
      if (mine.signal.aborted) return;
      if (isBackendError(error) && (error.status === 404 || error.status === 403))
        status = 'missing';
      else if (!trip) status = 'failed';
    }
  }

  $effect(() => {
    const source = backend;
    if (!source.mapBasemap) {
      basemap = undefined;
      return;
    }
    let active = true;
    void source
      .mapBasemap()
      .then((resolved) => {
        if (active) basemap = resolved;
      })
      .catch(() => {
        if (active) basemap = undefined;
      });
    return () => {
      active = false;
    };
  });

  $effect(() => {
    void load();
    const again = (): void => {
      if (document.visibilityState === 'visible') void load();
    };
    const timer = setInterval(again, 60_000);
    document.addEventListener('visibilitychange', again);
    return () => {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', again);
      reading?.abort();
    };
  });
</script>

{#if status === 'missing'}
  <NotFound {router} />
{:else if status === 'failed'}
  <div class="grid h-full place-items-center p-6 text-center">
    <div>
      <p class="text-muted-foreground" role="alert">{m.app_problem_load()}</p>
      <Button class="mt-4 roomy:min-h-touch" onclick={() => void load()}>{m.app_retry()}</Button>
    </div>
  </div>
{:else if !trip}
  <div class="flex h-full flex-col gap-4 p-4 sm:px-6" role="status">
    <span class="sr-only">{m.app_loading()}</span>
    <div class="flex items-center justify-between gap-3 border-b pb-3" aria-hidden="true">
      <div class="h-6 w-48 animate-pulse rounded bg-muted"></div>
      <div class="h-5 w-32 animate-pulse rounded bg-muted"></div>
    </div>
    <div class="grid min-h-0 flex-1 grid-cols-1 gap-4 sm:grid-cols-2" aria-hidden="true">
      <div class="animate-pulse rounded-lg border bg-muted/40 p-4"></div>
      <div class="animate-pulse rounded-lg border bg-muted/40 p-4"></div>
    </div>
  </div>
{:else}
  <div class="h-full min-h-0" data-testid="shared-trip">
    <TripScreen
      {trip}
      {files}
      {locale}
      {tab}
      {basemap}
      {noteId}
      onNote={(note: string) => {
        chosen = note;
        tab = 'notes';
      }}
      onTab={(next: TripTabName) => (tab = next)}
    />
  </div>
{/if}
