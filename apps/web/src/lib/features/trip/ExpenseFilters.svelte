<!--
  What the list of a trip's expenses is narrowed to: the kinds there are, who
  paid, the currency (where there are several) and words to look for; and one day,
  chosen above it in the strip of days (`DailyPace`). While it narrows anything it
  says how many expenses are left and what they come to in each currency, and
  offers to be cleared.
-->
<script lang="ts">
  import { tick, untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    expenseCurrencies,
    isFiltering,
    NO_EXPENSE_FILTER,
    sumsByCurrency,
    type ExpenseFilter,
  } from '$lib/logic/trip-expense-summary.ts';
  import { formatMoney } from '$lib/logic/trip-settle.ts';
  import type { TripExpense, TripTraveler } from '$lib/state/trip-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { categoryName, EXPENSE_CATEGORIES, shortDate } from './trip-format.ts';

  interface Props {
    expenses: readonly TripExpense[];
    /** The expenses the filter leaves. */
    shown: readonly TripExpense[];
    travelers: readonly TripTraveler[];
    filter: ExpenseFilter;
    onFilter: (filter: ExpenseFilter) => void;
    locale: string;
  }

  let { expenses, shown, travelers, filter, onFilter, locale }: Props = $props();

  /** The size of the app's toggle buttons (the views' toolbars); how a pressed one looks is below. */
  const TOGGLE = 'shrink-0 gap-1.5 px-2.5 roomy:h-touch roomy:px-3';
  /** A list to pick from, as the trip's other tools have theirs (`TripRouteCalc`). */
  const SELECT =
    'min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-xs roomy:min-h-touch';

  let bar = $state<HTMLElement | null>(null);
  let allKinds = $state<HTMLElement | null>(null);

  const categories = $derived(
    EXPENSE_CATEGORIES.filter((category) => expenses.some((one) => one.category === category)),
  );
  const currencies = $derived(expenseCurrencies(expenses));
  const result = $derived(
    isFiltering(filter)
      ? [
          ...(filter.day ? [shortDate(filter.day)] : []),
          m.trip_filter_count({ count: shown.length, total: expenses.length }),
          ...sumsByCurrency(shown).map((sum) => formatMoney(sum.amountMinor, sum.currency, locale)),
        ].join(' · ')
      : '',
  );

  const change = (part: Partial<ExpenseFilter>): void => {
    onFilter({ ...filter, ...part });
  };

  /** What the controls there are depend on. */
  const controls = $derived([...categories, currencies.length > 1, travelers.length > 0, result]);
  /**
   * A control may go while it has the focus: another deletes the last expense of its kind
   * or its currency. The focus is then kept in the bar.
   */
  $effect.pre(() => {
    if (controls.length === 0 || !untrack(() => bar?.contains(document.activeElement))) return;
    void tick().then(() => {
      if (bar && !bar.contains(document.activeElement)) allKinds?.focus();
    });
  });

  /** The button goes with the filter it clears: the focus stays in the bar. */
  function clear(): void {
    onFilter(NO_EXPENSE_FILTER);
    allKinds?.focus();
  }
</script>

<div
  bind:this={bar}
  class="filters"
  role="group"
  aria-label={m.trip_filter()}
  data-testid="trip-expense-filters"
>
  <Input
    type="search"
    aria-label={m.trip_filter_search()}
    placeholder={m.trip_filter_search()}
    bind:value={
      () => filter.query,
      (query: string) => {
        change({ query });
      }
    }
    class="roomy:h-touch"
    data-testid="trip-filter-search"
  />
  <div class="kinds" role="group" aria-label={m.trip_category()}>
    <Button
      bind:ref={allKinds}
      variant="outline"
      aria-pressed={filter.category === ''}
      class={TOGGLE}
      data-testid="trip-filter-category"
      data-category="all"
      onclick={() => {
        change({ category: '' });
      }}
    >
      {m.trip_filter_all()}
    </Button>
    {#each categories as category (category)}
      <Button
        variant="outline"
        aria-pressed={filter.category === category}
        class={TOGGLE}
        data-testid="trip-filter-category"
        data-category={category}
        onclick={() => {
          change({ category });
        }}
      >
        {categoryName(category)}
      </Button>
    {/each}
  </div>
  {#if travelers.length > 0 || currencies.length > 1}
    <div class="picks">
      {#if travelers.length > 0}
        <select
          aria-label={m.trip_paid_by()}
          class={SELECT}
          data-testid="trip-filter-payer"
          bind:value={
            () => filter.payer,
            (payer: string) => {
              change({ payer });
            }
          }
        >
          <option value="">{m.trip_filter_payer_all()}</option>
          {#each travelers as one (one.id)}<option value={one.id}>{one.name}</option>{/each}
        </select>
      {/if}
      {#if currencies.length > 1}
        <select
          aria-label={m.trip_currency()}
          class={SELECT}
          data-testid="trip-filter-currency"
          bind:value={
            () => filter.currency,
            (currency: string) => {
              change({ currency });
            }
          }
        >
          <option value="">{m.trip_filter_currency_all()}</option>
          {#each currencies as code (code)}<option value={code}>{code}</option>{/each}
        </select>
      {/if}
    </div>
  {/if}
  <div class="result">
    <!-- On the page from the start: a live region that appears with its words is often not read. -->
    <p class="count" role="status" data-testid="trip-filter-result">{result}</p>
    {#if result}
      <Button
        variant="ghost"
        size="sm"
        class="shrink-0 roomy:min-h-touch"
        data-testid="trip-filter-clear"
        onclick={clear}
      >
        {m.trip_filter_clear()}
      </Button>
    {/if}
  </div>
</div>

<style>
  .filters {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.5rem;
  }
  .kinds {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
  }
  /* Not `aria-pressed:` classes: in the dark the outline button's own `dark:` ones win over them. */
  .kinds :global([aria-pressed='true']) {
    border-color: var(--primary);
    background: color-mix(in oklab, var(--primary) 12%, transparent);
    color: var(--primary);
  }
  .picks {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(9rem, 100%), 1fr));
    gap: 0.5rem;
  }
  .result {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 0.5rem;
    align-items: center;
    justify-content: space-between;
  }
  .count {
    min-width: 0;
    overflow-wrap: anywhere;
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }
</style>
