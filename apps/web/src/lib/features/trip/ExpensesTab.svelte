<!--
  Expenses and settling up: who is on the trip and on which days, what was spent
  against the budget, by day and by kind, the settlement in the home currency, and
  the expenses by day in the currencies they were paid in (with receipts), narrowed
  by a filter or by a day or a kind pressed above. A trip shared by its
  link without its expenses (`share_hide_expenses`) says so instead.
-->
<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { prefersReducedMotion } from 'svelte/motion';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { categoryBuckets, dailyPace } from '$lib/logic/trip-budget.ts';
  import {
    filterExpenses,
    newExpenseDay,
    NO_EXPENSE_FILTER,
    sameFilter,
    standingFilter,
    type ExpenseFilter,
  } from '$lib/logic/trip-expense-summary.ts';
  import { formatMoney } from '$lib/logic/trip-settle.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';
  import type { TripExpense, TripExpenseCategory, TripTraveler } from '$lib/state/trip-types.ts';

  import BudgetGauge from './BudgetGauge.svelte';
  import CategoryBreakdown from './CategoryBreakdown.svelte';
  import DailyPace from './DailyPace.svelte';
  import ExpenseDrawer from './ExpenseDrawer.svelte';
  import ExpenseFilters from './ExpenseFilters.svelte';
  import SettlementPanel from './SettlementPanel.svelte';
  import TravelerDrawer from './TravelerDrawer.svelte';
  import type { TripFiles } from './trip-files.ts';
  import { categoryName, EXPENSE_CATEGORIES, shortDate, type TripShown } from './trip-format.ts';
  import { settlementText } from './trip-settlement-text.ts';
  import Vouchers from './Vouchers.svelte';

  interface Props {
    trip: TripShown;
    edit?: TripStore | undefined;
    files: TripFiles;
    locale: string;
    /** The day of the day note the reader is at: a new expense is likely that day's. */
    activeDayDate?: string | null | undefined;
    /** The reader's today, `YYYY-MM-DD`. */
    today: string;
  }

  let { trip, edit, files, locale, activeDayDate, today }: Props = $props();

  let expenseDrawer = $state<{ open: boolean; expense: TripExpense | undefined; key: number }>({
    open: false,
    expense: undefined,
    key: 0,
  });
  let travelerDrawer = $state<{ open: boolean; traveler: TripTraveler | undefined; key: number }>({
    open: false,
    traveler: undefined,
    key: 0,
  });
  let opener: HTMLElement | null = null;
  /** The filter as it was chosen; what of it still applies is `filter`. */
  let chosenFilter = $state.raw<ExpenseFilter>(NO_EXPENSE_FILTER);
  /**
   * A choice whose expenses are gone is forgotten once the server's trip says so: kept, it
   * would hide the next expense of another currency with no word of why. Until then it only
   * does not apply (`filter`), as a deletion refused brings them back.
   */
  $effect(() => {
    if (edit && edit.settlementState !== 'current') return;
    const standing = filter;
    if (
      !sameFilter(
        standing,
        untrack(() => chosenFilter),
      )
    )
      chosenFilter = standing;
  });

  const canEdit = $derived(edit?.canEdit ?? false);
  const nameOf = (id: string | null | undefined): string =>
    trip.travelers.find((one) => one.id === id)?.name ?? m.trip_nobody_yet();
  const filter = $derived(standingFilter(chosenFilter, trip.expenses, trip.travelers));
  const shown = $derived(filterExpenses(trip.expenses, filter, trip.travelers));
  let list = $state<HTMLElement | null>(null);
  let listHeading = $state<HTMLElement | null>(null);
  const listed = $derived(trip.expenses.length > 0);
  /**
   * The filters and the rows go with the last expense, which another may delete while one of
   * them has the focus: it is then kept at the list's heading.
   */
  $effect.pre(() => {
    const section = list;
    if (listed || !section?.contains(document.activeElement)) return;
    void tick().then(() => {
      if (!section.contains(document.activeElement)) listHeading?.focus();
    });
  });
  /** The expenses the filter leaves by their day, the days in order. */
  const byDay = $derived.by(() => {
    const days: [day: string, expenses: TripExpense[]][] = [];
    const sorted = [...shown].sort(
      (a, b) => a.expenseDate.localeCompare(b.expenseDate) || a.createdAt - b.createdAt,
    );
    for (const expense of sorted) {
      const last = days.at(-1);
      if (last?.[0] === expense.expenseDate) last[1].push(expense);
      else days.push([expense.expenseDate, [expense]]);
    }
    return days;
  });
  const range = (traveler: TripTraveler): string =>
    traveler.activeFrom || traveler.activeUntil
      ? `${traveler.activeFrom ? shortDate(traveler.activeFrom) : '…'}~${traveler.activeUntil ? shortDate(traveler.activeUntil) : '…'}`
      : m.trip_whole_trip();
  const firstDay = $derived(
    trip.settings.startDate ?? trip.notes.find((note) => note.dayDate)?.dayDate ?? '',
  );
  const newDay = $derived(
    newExpenseDay({
      openDay: activeDayDate,
      today,
      startDate: trip.settings.startDate,
      endDate: trip.settings.endDate,
      firstDay,
    }),
  );
  /** The settlement as a message, once there is an expense to tell of. */
  const copyText = $derived(
    trip.settlement && trip.settlement.totalsByCurrency.length > 0
      ? settlementText({
          title: trip.container.title,
          settings: trip.settings,
          settlement: trip.settlement,
          locale,
        })
      : undefined,
  );

  const paidDays = $derived(new Set(trip.expenses.map((one) => one.expenseDate)));
  const pace = $derived(
    dailyPace({
      startDate: trip.settings.startDate,
      endDate: trip.settings.endDate,
      noteDays: trip.notes.map((note) => (note.sectionKind === 'day' ? note.dayDate : undefined)),
      today,
      budgetMinor: trip.settlement?.budgetHomeMinor,
      totalsByDay: trip.settlement?.totalsByDay ?? [],
      expenses: trip.expenses,
      unmappedCurrencies: trip.settlement?.unmappedCurrencies,
    }),
  );
  const kinds = $derived(
    categoryBuckets(EXPENSE_CATEGORIES, trip.settlement?.totalsByCategory ?? [], trip.expenses),
  );

  /**
   * Shows the expenses of a day or a kind pressed above the list: all of them, as its bar
   * counts them all, so whatever else narrowed the list is let go. Pressed again, all are back.
   */
  function narrowTo(part: Partial<ExpenseFilter>): void {
    const next = { ...NO_EXPENSE_FILTER, ...part };
    if (sameFilter(next, filter)) {
      chosenFilter = NO_EXPENSE_FILTER;
      return;
    }
    chosenFilter = next;
    listHeading?.focus({ preventScroll: true });
    listHeading?.scrollIntoView({
      block: 'start',
      behavior: prefersReducedMotion.current ? 'auto' : 'smooth',
    });
  }

  /** An expense just added is not left hidden by the filter, as if it had not been saved. */
  function showAdded(expense: TripExpense): void {
    if (filterExpenses([expense], chosenFilter, trip.travelers).length === 0) {
      chosenFilter = NO_EXPENSE_FILTER;
    }
  }
  function openExpense(expense: TripExpense | undefined, from: HTMLElement): void {
    opener = from;
    expenseDrawer = { open: true, expense, key: expenseDrawer.key + 1 };
  }
  function openTraveler(traveler: TripTraveler | undefined, from: HTMLElement): void {
    opener = from;
    travelerDrawer = { open: true, traveler, key: travelerDrawer.key + 1 };
  }
</script>

<div class="expenses" data-testid="trip-expenses">
  <section class="block" aria-labelledby="travelers-title">
    <h2 id="travelers-title" class="block-title">{m.trip_travelers()}</h2>
    <ul class="travelers">
      {#each trip.travelers as traveler (traveler.id)}
        <li>
          <button
            type="button"
            class="traveler"
            disabled={!canEdit}
            data-testid="trip-traveler"
            onclick={(event) => {
              openTraveler(traveler, event.currentTarget);
            }}
          >
            <strong>{traveler.name}</strong>
            <span class="muted">{range(traveler)}</span>
          </button>
        </li>
      {/each}
      {#if canEdit}
        <li>
          <button
            type="button"
            class="traveler traveler-add"
            data-testid="trip-add-traveler"
            onclick={(event) => {
              openTraveler(undefined, event.currentTarget);
            }}
          >
            + {m.trip_add_traveler()}
          </button>
        </li>
      {/if}
    </ul>
  </section>

  {#if trip.settlement}
    {#if listed || typeof trip.settlement.budgetHomeMinor === 'number'}
      <section
        class="block"
        aria-labelledby="spend-title"
        aria-busy={edit?.settlementState === 'updating'}
        data-testid="trip-spend"
      >
        <h2 id="spend-title" class="block-title">{m.trip_spend_title()}</h2>
        <!-- The settlement below announces it, with the button to read it again. -->
        {#if edit?.settlementState === 'unread'}
          <p class="muted" data-testid="trip-spend-stale">{m.trip_spend_stale()}</p>
        {/if}
        <BudgetGauge settlement={trip.settlement} {locale} />
        {#if listed}
          <DailyPace
            {pace}
            {paidDays}
            currency={trip.settlement.homeCurrency}
            {locale}
            day={filter.day}
            onDay={(day: string) => {
              narrowTo({ day });
            }}
          />
          <CategoryBreakdown
            {kinds}
            currency={trip.settlement.homeCurrency}
            {locale}
            chosen={filter.category}
            onChoose={(category: TripExpenseCategory) => {
              narrowTo({ category });
            }}
          />
        {/if}
      </section>
    {/if}
    <SettlementPanel
      settlement={trip.settlement}
      rates={trip.settings.exchangeRates}
      {edit}
      {locale}
      {copyText}
    />
  {:else}
    <p class="muted">{m.trip_expenses_hidden()}</p>
  {/if}

  <section bind:this={list} class="block" aria-labelledby="expenses-title">
    <div class="block-head">
      <h2 bind:this={listHeading} id="expenses-title" class="block-title" tabindex="-1">
        {m.trip_expense_list()}
      </h2>
      {#if canEdit}
        <button
          type="button"
          class="add"
          data-testid="trip-add-expense"
          onclick={(event) => {
            openExpense(undefined, event.currentTarget);
          }}
        >
          + {m.trip_add_expense()}
        </button>
      {/if}
    </div>
    {#if listed}
      <ExpenseFilters
        expenses={trip.expenses}
        {shown}
        travelers={trip.travelers}
        {filter}
        onFilter={(next: ExpenseFilter) => (chosenFilter = next)}
        {locale}
      />
    {/if}
    {#each byDay as [day, expenses] (day)}
      <h3 class="day">{shortDate(day)}</h3>
      <ul class="rows">
        {#each expenses as expense (expense.id)}
          <li class="row" data-testid="trip-expense">
            <button
              type="button"
              class="row-main"
              disabled={!canEdit}
              onclick={(event) => {
                openExpense(expense, event.currentTarget);
              }}
            >
              <span class="row-title">{expense.title}</span>
              <span class="muted">
                {categoryName(expense.category)} · {m.trip_paid_by_name({
                  name: nameOf(expense.paidByTravelerId),
                })}
              </span>
            </button>
            <span class="row-amount">
              {formatMoney(expense.amountMinor, expense.currency, locale)}
            </span>
            {#if expense.fileIds.length > 0}
              <Vouchers fileIds={expense.fileIds} {files} label={m.trip_receipt()} />
            {/if}
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted" data-testid="trip-expenses-none">
        {listed ? m.trip_filter_empty() : m.trip_expenses_empty()}
      </p>
    {/each}
  </section>
</div>

{#if edit && expenseDrawer.open}
  {#key expenseDrawer.key}
    <ExpenseDrawer
      bind:open={expenseDrawer.open}
      expense={expenseDrawer.expense}
      travelers={trip.travelers}
      day={newDay}
      currency={trip.settings.defaultTripCurrency}
      {edit}
      {files}
      returnFocus={() => opener}
      onAdded={showAdded}
    />
  {/key}
{/if}
{#if edit && travelerDrawer.open}
  {#key travelerDrawer.key}
    <TravelerDrawer
      bind:open={travelerDrawer.open}
      traveler={travelerDrawer.traveler}
      {edit}
      returnFocus={() => opener}
    />
  {/key}
{/if}

<style>
  .expenses {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1rem;
    padding: 0.75rem 0;
  }
  .block {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.5rem;
  }
  .block-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
  }
  .block-title {
    font-weight: 500;
    scroll-margin-top: 0.75rem;
  }
  .muted {
    color: var(--muted-foreground);
    font-size: var(--text-sm);
  }
  .travelers {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
  }
  .traveler {
    display: inline-flex;
    gap: 0.5rem;
    align-items: baseline;
    min-height: 2.75rem;
    padding: 0 0.875rem;
    border: 1px solid var(--border);
    border-radius: 999px;
    font-variant-numeric: tabular-nums;
  }
  .traveler-add,
  .add {
    border-style: dashed;
    color: var(--muted-foreground);
  }
  .add {
    min-height: 2.75rem;
    padding: 0 0.875rem;
    border: 1px dashed var(--border);
    border-radius: 999px;
    font-size: var(--text-sm);
  }
  .traveler:focus-visible,
  .add:focus-visible,
  .row-main:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .day {
    margin-top: 0.5rem;
    font-size: var(--text-sm);
    color: var(--muted-foreground);
    font-variant-numeric: tabular-nums;
  }
  .rows {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.25rem;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 0.75rem;
    align-items: center;
    padding: 0.5rem 0.75rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
  }
  .row-main {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    flex: 1;
    min-width: 0;
    min-height: 2.75rem;
    text-align: start;
  }
  .row-title {
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  .row-amount {
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
</style>
