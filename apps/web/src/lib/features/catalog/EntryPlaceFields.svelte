<!--
  The place fields inside `EntryDrawer.svelte`: existing coordinates (with clear),
  a map-link/coordinates field that can be checked offline on the server via
  `parseCatalogLocation`, plus editable place name and region.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { TripParsedLocation } from '$lib/logic/trip-wire.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { CatalogEntry } from '$lib/state/catalog-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import type { CatalogHub } from './catalog-hub.svelte.ts';
  import { placed, type EntryDraft } from './catalog.ts';

  interface Props {
    hub: CatalogHub;
    current: CatalogEntry | undefined;
    draft: EntryDraft;
    resetKey: string;
  }

  let { hub, current, draft = $bindable(), resetKey }: Props = $props();

  const uid = $props.id();

  let parsing = $state(false);
  let parsed = $state.raw<TripParsedLocation | undefined>(undefined);
  let parseProblem = $state('');
  let parseSeq = 0;
  let controller: AbortController | undefined;

  $effect(() => {
    const key = resetKey;
    untrack(() => {
      if (key === '') return;
      parseSeq += 1;
      controller?.abort();
      controller = undefined;
      parsing = false;
      parsed = undefined;
      parseProblem = '';
    });
    return () => {
      parseSeq += 1;
      controller?.abort();
      controller = undefined;
    };
  });

  const canParse = $derived(
    Boolean(hub.api.parseLocation) && !parsing && draft.locationText.trim() !== '',
  );

  async function parseText(raw: string): Promise<void> {
    const parser = hub.api.parseLocation;
    const text = raw.trim();
    if (!parser || text === '') return;
    const turn = ++parseSeq;
    controller?.abort();
    const stop = new AbortController();
    controller = stop;
    parsing = true;
    parseProblem = '';
    try {
      const result = await parser(hub.workspaceId, text, stop.signal);
      if (turn !== parseSeq) return;
      parsed = result;
      draft.clearPlace = false;
      if (result.label && draft.placeName.trim() === '') {
        draft.placeName = result.label;
      }
    } catch (failure: unknown) {
      if (turn !== parseSeq || stop.signal.aborted) return;
      parsed = undefined;
      parseProblem =
        isBackendError(failure) && failure.status === 400
          ? m.catalog_location_unread()
          : m.catalog_location_parse_failed();
    } finally {
      if (turn === parseSeq) {
        parsing = false;
        controller = undefined;
      }
    }
  }

  function handlePaste(event: ClipboardEvent): void {
    if (!hub.api.parseLocation) return;
    const pasted = event.clipboardData?.getData('text').trim() ?? '';
    if (pasted !== '') void parseText(pasted);
  }
</script>

<fieldset class="field place">
  <legend>{m.catalog_entry_place()}</legend>
  {#if current && placed(current) && !draft.clearPlace}
    <p class="placed" data-testid="catalog-entry-placed">
      {m.catalog_entry_placed_at({
        place: current.placeName || `${current.lat.toFixed(4)}, ${current.lng.toFixed(4)}`,
      })}
      <button type="button" class="link" onclick={() => (draft.clearPlace = true)}>
        {m.catalog_entry_clear_place()}
      </button>
    </p>
  {/if}
  <div class="field">
    <label for={`${uid}-location`}>{m.catalog_entry_location()}</label>
    <div class="location-row">
      <Input
        id={`${uid}-location`}
        data-testid="catalog-entry-location"
        inputmode="url"
        placeholder="https://maps.google.com/… · 37.5665, 126.9780"
        aria-describedby={`${uid}-location-hint`}
        aria-invalid={parseProblem ? true : undefined}
        bind:value={draft.locationText}
        oninput={() => {
          parsed = undefined;
          parseProblem = '';
        }}
        onpaste={handlePaste}
      />
      {#if hub.api.parseLocation}
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="shrink-0 roomy:min-h-touch"
          disabled={!canParse}
          data-testid="catalog-entry-location-parse"
          onclick={() => void parseText(draft.locationText)}
        >
          {parsing ? m.catalog_location_parsing() : m.catalog_location_parse()}
        </Button>
      {/if}
    </div>
  </div>
  {#if parsed}
    <p class="parsed" role="status" data-testid="catalog-entry-location-parsed">
      {m.catalog_location_parsed({
        coords: `${parsed.lat.toFixed(4)}, ${parsed.lng.toFixed(4)}`,
      })}{parsed.label ? ` · ${parsed.label}` : ''}
    </p>
  {/if}
  {#if parseProblem}
    <p class="parse-error" role="alert" data-testid="catalog-entry-location-error">
      {parseProblem}
    </p>
  {/if}
  <p id={`${uid}-location-hint`} class="hint">{m.catalog_entry_location_hint()}</p>
  <div class="pair">
    <label class="field">
      <span>{m.catalog_entry_place_name()}</span>
      <Input data-testid="catalog-entry-place-name" maxlength={200} bind:value={draft.placeName} />
    </label>
    <label class="field">
      <span>{m.catalog_entry_region()}</span>
      <Input data-testid="catalog-entry-region" maxlength={100} bind:value={draft.region} />
    </label>
  </div>
</fieldset>

<style>
  .field {
    display: flex;
    flex-direction: column;
    gap: 0.375rem;
    min-width: 0;
    margin: 0;
    padding: 0;
    border: 0;
    font-size: 0.875rem;
  }
  .field > span,
  .field > label,
  legend {
    color: var(--muted-foreground);
    font-size: 0.8125rem;
    font-weight: 600;
  }
  legend {
    margin-bottom: 0.375rem;
  }
  .place {
    gap: 0.5rem;
  }
  .location-row {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .pair {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0.5rem;
  }
  .hint,
  .placed,
  .parsed,
  .parse-error {
    margin: 0;
    font-size: 0.75rem;
  }
  .hint,
  .placed {
    color: var(--muted-foreground);
  }
  .parsed {
    color: var(--foreground);
    font-variant-numeric: tabular-nums;
  }
  .parse-error {
    color: var(--destructive);
  }
  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--primary);
    font-size: 0.8125rem;
    text-decoration: underline;
    cursor: pointer;
  }
</style>
