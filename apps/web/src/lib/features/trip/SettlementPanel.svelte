<!--
  Settling up, in the home currency: the whole spent, by currency and by
  kind; who paid and who owes what (a table); and the fewest transfers that
  settle it, `A → B: 금액`. Currencies without a rate are named, with a field
  for the rate for one who may change the trip.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { formatMoney } from '$lib/logic/trip-timeline.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';
  import type { TripSettlementSummary } from '$lib/state/trip-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { categoryName } from './trip-format.ts';

  interface Props {
    settlement: TripSettlementSummary;
    rates: Readonly<Record<string, number>>;
    edit?: TripStore | undefined;
    locale: string;
  }

  let { settlement, rates, edit, locale }: Props = $props();

  const home = $derived(settlement.homeCurrency);
  const money = (minor: number): string => formatMoney(minor, home, locale);
  let rateDrafts = $state<Record<string, string>>({});

  function saveRate(code: string): void {
    const rate = Number((rateDrafts[code] ?? '').replace(/,/g, ''));
    if (!edit || !Number.isFinite(rate) || rate <= 0) return;
    void edit.putSettings({ exchangeRates: { ...rates, [code]: rate } }).catch(() => undefined);
  }
</script>

<section class="settle" aria-labelledby="settle-title" data-testid="trip-settlement">
  <h2 id="settle-title" class="settle-title">{m.trip_settle_title()}</h2>
  <p class="settle-total" data-testid="trip-settle-total">
    {m.trip_settle_total({ amount: money(settlement.totalHomeMinor) })}
  </p>
  {#if settlement.totalsByCurrency.length > 1 || settlement.totalsByCategory.length > 0}
    <div class="settle-split">
      <ul class="settle-list" aria-label={m.trip_by_currency()}>
        {#each settlement.totalsByCurrency as total (total.currency)}
          <li>
            <span>{formatMoney(total.amountMinor, total.currency, locale)}</span>
            {#if total.currency !== home}<span class="muted">≈ {money(total.homeMinor)}</span>{/if}
          </li>
        {/each}
      </ul>
      <ul class="settle-list" aria-label={m.trip_by_category()}>
        {#each settlement.totalsByCategory as total (total.category)}
          <li>
            <span>{categoryName(total.category)}</span><span class="muted">
              {money(total.homeMinor)}
            </span>
          </li>
        {/each}
      </ul>
    </div>
  {/if}
  {#each settlement.unmappedCurrencies as code (code)}
    <div class="settle-rate" role="status" data-testid="trip-rate-missing">
      <span>{m.trip_rate_missing({ currency: code, home })}</span>
      {#if edit?.canEdit}
        <form
          class="settle-rate-form"
          onsubmit={(event) => {
            event.preventDefault();
            saveRate(code);
          }}
        >
          <label class="sr-only" for={`rate-${code}`}>
            {m.trip_rate_label({ currency: code, home })}
          </label>
          <Input
            id={`rate-${code}`}
            inputmode="decimal"
            bind:value={rateDrafts[code]}
            placeholder={`1 ${code} = ? ${home}`}
          />
          <Button type="submit" variant="outline" size="sm" class="roomy:min-h-touch">
            {m.trip_save()}
          </Button>
        </form>
      {/if}
    </div>
  {/each}
  {#if settlement.travelerBalances.length > 0}
    <table class="settle-table" data-testid="trip-balances">
      <thead>
        <tr>
          <th scope="col">{m.trip_traveler_name()}</th>
          <th scope="col">{m.trip_paid()}</th>
          <th scope="col">{m.trip_owed()}</th>
          <th scope="col">{m.trip_net()}</th>
        </tr>
      </thead>
      <tbody>
        {#each settlement.travelerBalances as balance (balance.travelerId)}
          <tr>
            <th scope="row">{balance.travelerName}</th>
            <td>{money(balance.paidHomeMinor)}</td>
            <td>{money(balance.owedHomeMinor)}</td>
            <td data-sign={Math.sign(balance.netHomeMinor)}>{money(balance.netHomeMinor)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
  <h3 class="settle-sub">{m.trip_transfers()}</h3>
  <ul class="settle-transfers" data-testid="trip-transfers">
    {#each settlement.transfers as transfer (`${transfer.fromTravelerId}-${transfer.toTravelerId}`)}
      <li data-testid="trip-transfer">
        <strong>{transfer.fromTravelerName}</strong> → <strong>{transfer.toTravelerName}</strong>:
        <span class="amount">{money(transfer.amountHomeMinor)}</span>
      </li>
    {:else}
      <li class="muted">{m.trip_transfers_none()}</li>
    {/each}
  </ul>
  {#if settlement.unassignedExpenseIds.length > 0}
    <p class="muted">
      {m.trip_unassigned({
        count: settlement.unassignedExpenseIds.length,
        amount: money(settlement.unassignedHomeMinor),
      })}
    </p>
  {/if}
</section>

<style>
  .settle {
    display: grid;
    gap: 0.75rem;
    padding: 1rem;
    border: 1px solid var(--border);
    border-radius: calc(var(--radius) * 1.4);
    font-variant-numeric: tabular-nums;
  }
  .settle-title {
    font-weight: 600;
  }
  .settle-total {
    font-size: var(--text-xl);
    font-weight: 600;
  }
  .settle-split {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr));
    gap: 0.75rem;
  }
  .settle-list {
    display: grid;
    gap: 0.25rem;
    font-size: var(--text-sm);
  }
  .settle-list li {
    display: flex;
    justify-content: space-between;
    gap: 0.5rem;
  }
  .muted {
    color: var(--muted-foreground);
    font-size: var(--text-sm);
  }
  .settle-rate {
    display: grid;
    gap: 0.375rem;
    padding: 0.5rem 0.75rem;
    border-radius: var(--radius-md);
    background: var(--muted);
    font-size: var(--text-sm);
  }
  .settle-rate-form {
    display: flex;
    gap: 0.5rem;
  }
  .settle-table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-sm);
  }
  .settle-table th,
  .settle-table td {
    padding: 0.375rem 0.25rem;
    border-bottom: 1px solid var(--border);
    text-align: end;
  }
  .settle-table th:first-child {
    text-align: start;
  }
  .settle-table thead th {
    font-weight: 500;
    color: var(--muted-foreground);
  }
  .settle-table td[data-sign='-1'] {
    color: var(--destructive);
  }
  .settle-sub {
    font-size: var(--text-sm);
    font-weight: 600;
  }
  .settle-transfers {
    display: grid;
    gap: 0.25rem;
  }
  .amount {
    font-weight: 600;
  }
</style>
