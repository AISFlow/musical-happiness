<!--
  Where a trip's money went: every kind of expense, from the most spent on, with
  its sum in the home currency, its part of the whole, and that part as a bar.
  The bars are one measure, so one colour; the words and numbers beside them
  say all that the bars do. A kind with expenses is pressed for them: the list
  is narrowed to that kind, and pressed again to all.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CategoryBucket } from '$lib/logic/trip-budget.ts';
  import { formatShare, type ExpenseFilter } from '$lib/logic/trip-expense-summary.ts';
  import { formatMoney } from '$lib/logic/trip-settle.ts';
  import type { TripExpenseCategory } from '$lib/state/trip-types.ts';

  import { categoryName } from './trip-format.ts';

  interface Props {
    kinds: readonly CategoryBucket[];
    /** The home currency, which the sums are in. */
    currency: string;
    locale: string;
    /** The kind the list is narrowed to; empty for none. */
    chosen: ExpenseFilter['category'];
    onChoose: (category: TripExpenseCategory) => void;
  }

  let { kinds, currency, locale, chosen, onChoose }: Props = $props();
</script>

<ul class="breakdown" aria-label={m.trip_by_category()} data-testid="trip-category-breakdown">
  {#each kinds as row (row.category)}
    <li data-testid="trip-category-share" data-category={row.category}>
      {#snippet share()}
        <span class="line">
          <span>{categoryName(row.category)}</span>
          <span class="sum">
            {formatMoney(row.homeMinor, currency, locale)}
            <span class="share">{formatShare(row.share, locale)}</span>
          </span>
        </span>
        <span class="track" aria-hidden="true">
          <span class="bar" style:--share={`${String(row.share * 100)}%`}></span>
        </span>
      {/snippet}
      {#if row.count > 0}
        <button
          type="button"
          class="row"
          aria-pressed={chosen === row.category}
          onclick={() => {
            onChoose(row.category);
          }}
        >
          {@render share()}
        </button>
      {:else}
        <span class="row none">{@render share()}</span>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .breakdown {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-content: start;
    font-size: var(--text-sm);
  }
  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.25rem;
    align-content: center;
    width: 100%;
    min-height: 2.75rem;
    padding: 0.25rem 0.5rem;
    border-radius: var(--radius-md);
    text-align: start;
  }
  .row.none {
    min-height: 0;
    color: var(--muted-foreground);
  }
  button.row:hover {
    background: var(--muted);
  }
  button.row:hover .track {
    background: var(--background);
  }
  button.row[aria-pressed='true'] {
    background: color-mix(in oklab, var(--primary) 12%, transparent);
    color: var(--primary);
  }
  button.row:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 0 0.5rem;
  }
  .sum {
    font-variant-numeric: tabular-nums;
  }
  .share {
    display: inline-block;
    min-width: 3.25rem;
    color: var(--muted-foreground);
    text-align: end;
  }
  .track {
    display: block;
    overflow: hidden;
    height: 0.375rem;
    border-radius: 0.1875rem;
    background: var(--muted);
  }
  .bar {
    display: block;
    width: var(--share);
    height: 100%;
    border-start-end-radius: 0.1875rem;
    border-end-end-radius: 0.1875rem;
    background: var(--chart-3);
  }
  /* The system's colours in forced colours: a background alone is not drawn there. */
  @media (forced-colors: active) {
    .track {
      border: 1px solid CanvasText;
    }
    .bar {
      forced-color-adjust: none;
      background: CanvasText;
    }
  }
</style>
