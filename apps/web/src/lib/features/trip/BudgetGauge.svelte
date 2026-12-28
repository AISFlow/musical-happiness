<!--
  How much of the trip's budget is spent, in the home currency: a gauge, and in words what is
  left or how far over it is. Over the budget, the gauge is as long as what was spent, and
  what goes past the budget has its own colour. The currencies whose expenses were not all
  converted are named, with a budget or without: what was not is in no sum here.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { budgetUse } from '$lib/logic/trip-budget.ts';
  import { formatShare } from '$lib/logic/trip-expense-summary.ts';
  import { formatMoney } from '$lib/logic/trip-settle.ts';
  import type { TripSettlementSummary } from '$lib/state/trip-types.ts';

  interface Props {
    settlement: TripSettlementSummary;
    locale: string;
  }

  let { settlement, locale }: Props = $props();

  const money = (minor: number): string => formatMoney(minor, settlement.homeCurrency, locale);
  const use = $derived(budgetUse(settlement));
</script>

{#if use}
  {@const over = use.leftMinor < 0}
  {@const budget = money(use.budgetMinor)}
  {@const share = formatShare(use.percent / 100, locale)}
  <div class="gauge">
    <div
      class="track"
      role="meter"
      aria-label={m.trip_budget_meter()}
      aria-valuemin="0"
      aria-valuemax={use.budgetMinor}
      aria-valuenow={Math.min(use.spentMinor, use.budgetMinor)}
      aria-valuetext={m.trip_budget_spent({ amount: money(use.spentMinor), budget, share })}
      data-testid="trip-budget-meter"
    >
      <!-- Over the budget, its own part of what was spent; the rest goes past it. -->
      <span
        class="spent"
        style:--part={`${String(over ? (use.budgetMinor / use.spentMinor) * 100 : use.percent)}%`}
      ></span>
      {#if over}<span class="past"></span>{/if}
    </div>
    <p class={['words', { over }]} role="status">
      <span data-testid="trip-budget-left">
        {over
          ? m.trip_budget_over({ budget, amount: money(-use.leftMinor) })
          : m.trip_budget_left({ budget, amount: money(use.leftMinor) })}
      </span>
      <span aria-hidden="true">{share}</span>
    </p>
  </div>
{/if}
{#if settlement.unmappedCurrencies.length > 0}
  <p class="unmapped" role="status" data-testid="trip-spend-unmapped">
    {m.trip_spend_unmapped({ currencies: settlement.unmappedCurrencies.join(', ') })}
  </p>
{/if}

<style>
  .gauge {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.375rem;
  }
  .track {
    display: flex;
    gap: 2px;
    overflow: hidden;
    height: 0.75rem;
    border-radius: 0.375rem;
    background: var(--muted);
  }
  .spent {
    width: var(--part);
    background: var(--chart-3);
  }
  .past {
    flex: 1;
    background: var(--destructive);
  }
  .words {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 0 0.75rem;
    color: var(--muted-foreground);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }
  .words.over {
    color: var(--destructive);
    font-weight: 500;
  }
  .unmapped {
    padding: 0.5rem 0.75rem;
    border-radius: var(--radius-md);
    background: var(--muted);
    font-size: var(--text-sm);
  }
  /* The system's colours in forced colours: a background alone is not drawn there. */
  @media (forced-colors: active) {
    .track {
      border: 1px solid CanvasText;
    }
    .spent,
    .past {
      forced-color-adjust: none;
      background: CanvasText;
    }
    .past {
      background: Mark;
    }
  }
</style>
