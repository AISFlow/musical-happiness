<!--
  A trip's settings: its dates, its home currency (the settlement's) and the
  usual currency of its expenses, what a link shared with companions leaves
  out, and whether the places of the trip may be sent to the map service of
  the organization (Google, through the server) to look places up, measure
  routes and draw a picture of the map. Off by default in one's own space,
  where nothing leaves unless this is turned on; links and coordinates pasted
  in are read on the device either way.

  Saving sends only what was changed here, so that what another changed
  meanwhile stays; a new home currency carries the rates over to it
  (`rebasedRates`), or clears them where it has none, and the budget as
  written, in it (`settingsToSave`).
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { TRIP } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { currencyExponent, isValidTripCurrency, parseMoney } from '$lib/logic/trip-settle.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';
  import type { TripSettingsUpdate } from '$lib/state/trip-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  import TripDrawer from './TripDrawer.svelte';
  import { settingsToSave, type TripShown } from './trip-format.ts';

  interface Props {
    open: boolean;
    trip: TripShown;
    edit: TripStore;
    /** The reader's own space: the places stay here unless the reader lets them out. */
    own: boolean;
    returnFocus: () => HTMLElement | null | undefined;
  }

  let { open = $bindable(), trip, edit, own, returnFocus }: Props = $props();

  const uid = $props.id();
  const start = untrack(() => trip.settings);
  let startDate = $state(start.startDate ?? '');
  let endDate = $state(start.endDate ?? '');
  let homeCurrency = $state(start.homeCurrency);
  let tripCurrency = $state(start.defaultTripCurrency);
  /** The budget in the home currency, as written (`120000`, `1500.50`); empty for none. */
  let budget = $state(
    start.budgetHomeMinor === null || start.budgetHomeMinor === undefined
      ? ''
      : String(start.budgetHomeMinor / 10 ** currencyExponent(start.homeCurrency)),
  );
  let hideExpenses = $state(start.shareHideExpenses);
  let hideNotes = $state(start.shareHideSensitiveNotes);
  let externalGeo = $state(start.allowExternalGeo);
  let saving = $state(false);
  let failed = $state(false);

  const geo = $derived(trip.geoStatus);
  const serviceReady = $derived(geo !== undefined && geo.effectiveSource !== 'none');

  let budgetInvalid = $state(false);
  let homeCurrencyInvalid = $state(false);
  let tripCurrencyInvalid = $state(false);

  /** The budget in minor units of the home currency; null for none, undefined for what is no amount. */
  function budgetMinor(): number | null | undefined {
    if (!budget.trim()) return null;
    return parseMoney(budget, homeCurrency.trim().toUpperCase() || start.homeCurrency);
  }

  /** The settings as written here. */
  function written(): TripSettingsUpdate {
    return {
      startDate: startDate.trim() || null,
      endDate: endDate.trim() || null,
      homeCurrency: homeCurrency.trim().toUpperCase(),
      defaultTripCurrency: tripCurrency.trim().toUpperCase(),
      budgetHomeMinor: budgetMinor() ?? null,
      shareHideExpenses: hideExpenses,
      shareHideSensitiveNotes: hideNotes,
      allowExternalGeo: externalGeo,
    };
  }
  /** What saving at once would send: a save sends only what differs from it. */
  const opened = untrack(written);

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    homeCurrencyInvalid = !isValidTripCurrency(homeCurrency.trim().toUpperCase());
    tripCurrencyInvalid = !isValidTripCurrency(tripCurrency.trim().toUpperCase());
    budgetInvalid = budgetMinor() === undefined;
    if (homeCurrencyInvalid || tripCurrencyInvalid || budgetInvalid) {
      failed = homeCurrencyInvalid || tripCurrencyInvalid;
      return;
    }
    // The rates are to the home currency, and the budget in it: they move with it.
    const changes = settingsToSave(written(), opened, edit.snapshot?.settings ?? start);
    if (Object.keys(changes).length === 0) {
      open = false;
      return;
    }
    saving = true;
    failed = false;
    try {
      await edit.putSettings(changes);
      open = false;
    } catch {
      failed = true;
    } finally {
      saving = false;
    }
  }
</script>

<TripDrawer bind:open title={m.trip_settings()} {returnFocus} testId="trip-settings-drawer">
  <form id={`${uid}-form`} class="form" novalidate onsubmit={(event) => void save(event)}>
    <div class="pair">
      <label class="field">
        <span>{m.trip_start_date()}</span><Input
          type="date"
          bind:value={startDate}
          data-testid="trip-start-date"
        />
      </label>
      <label class="field">
        <span>{m.trip_end_date()}</span><Input
          type="date"
          bind:value={endDate}
          data-testid="trip-end-date"
        />
      </label>
    </div>
    <div class="pair">
      <label class="field">
        <span>{m.trip_home_currency()}</span><Input
          bind:value={homeCurrency}
          maxlength={TRIP.currencyMaxChars}
          aria-invalid={homeCurrencyInvalid || undefined}
          data-testid="trip-home-currency"
        />
      </label>
      <label class="field">
        <span>{m.trip_trip_currency()}</span><Input
          bind:value={tripCurrency}
          maxlength={TRIP.currencyMaxChars}
          aria-invalid={tripCurrencyInvalid || undefined}
          data-testid="trip-trip-currency"
        />
      </label>
    </div>
    <label class="field">
      <span>{m.trip_budget()}</span><Input
        bind:value={budget}
        inputmode="decimal"
        aria-invalid={budgetInvalid || undefined}
        aria-describedby={budgetInvalid ? `${uid}-budget-error` : undefined}
        data-testid="trip-budget"
      />
    </label>
    {#if budgetInvalid}
      <p id={`${uid}-budget-error`} class="failed" role="alert" data-testid="trip-budget-invalid">
        {m.trip_amount_invalid()}
      </p>
    {/if}
    <fieldset class="group">
      <legend>{m.trip_shared_link_hides()}</legend>
      <label class="switch"><Switch bind:checked={hideExpenses} />{m.trip_hide_expenses()}</label>
      <label class="switch"><Switch bind:checked={hideNotes} />{m.trip_hide_notes()}</label>
    </fieldset>
    <fieldset class="group geo" data-testid="trip-geo-setting">
      <legend>{m.trip_external_geo()}</legend>
      <label class="switch">
        <Switch bind:checked={externalGeo} data-testid="trip-external-geo" />
        {m.trip_external_geo_allow()}
      </label>
      <p class="notice">{own ? m.trip_external_geo_notice_own() : m.trip_external_geo_notice()}</p>
      {#if !serviceReady}
        <p class="notice">{m.trip_external_geo_unset()}</p>
      {/if}
    </fieldset>
    {#if failed}<p role="alert" class="failed">{m.trip_save_failed()}</p>{/if}
  </form>
  {#snippet footer()}
    <Button
      variant="outline"
      class="roomy:min-h-touch"
      disabled={saving}
      data-testid="trip-settings-cancel"
      onclick={() => (open = false)}
    >
      {m.shared_cancel()}
    </Button>
    <Button
      type="submit"
      form={`${uid}-form`}
      class="min-w-20 roomy:min-h-touch"
      disabled={saving}
      data-testid="trip-settings-save"
    >
      {m.trip_save()}
    </Button>
  {/snippet}
</TripDrawer>

<style>
  .form {
    display: grid;
    gap: 1rem;
    min-width: 0;
  }
  .field {
    display: grid;
    gap: 0.25rem;
    min-width: 0;
    font-size: var(--text-sm);
  }
  .field > span,
  .group > legend {
    color: var(--muted-foreground);
    font-size: var(--text-sm);
  }
  /* Two fields of a row share it, however wide the value of either (iOS's dates). */
  .pair {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 0.75rem;
    min-width: 0;
  }
  .group {
    display: grid;
    gap: 0.25rem;
    min-width: 0;
  }
  .geo {
    padding: 0.75rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
  }
  .switch {
    display: flex;
    gap: 0.5rem;
    align-items: center;
    min-height: 2.75rem;
    font-size: var(--text-sm);
  }
  .notice {
    font-size: var(--text-xs);
    color: var(--muted-foreground);
  }
  .failed {
    color: var(--destructive);
    font-size: var(--text-sm);
  }
</style>
