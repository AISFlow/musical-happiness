<!--
  Where a trip's money went: each kind of expense from the most spent on, with
  its sum in the home currency, its part of the whole, and that part as a bar.
  The bars are one measure, so one colour; the words and numbers beside them
  say all that the bars do.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { categoryShares, formatShare } from '$lib/logic/trip-expense-summary.ts';
  import { formatMoney } from '$lib/logic/trip-settle.ts';
  import type { TripCategoryTotal } from '$lib/state/trip-types.ts';

  import { categoryName } from './trip-format.ts';

  interface Props {
    totals: readonly TripCategoryTotal[];
    /** The home currency, which the sums are in. */
    currency: string;
    locale: string;
  }

  let { totals, currency, locale }: Props = $props();

  const rows = $derived(categoryShares(totals));
</script>

<ul class="breakdown" aria-label={m.trip_by_category()} data-testid="trip-category-breakdown">
  {#each rows as row (row.category)}
    <li data-testid="trip-category-share" data-category={row.category}>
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
    </li>
  {/each}
</ul>

<style>
  .breakdown {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.5rem;
    align-content: start;
    font-size: var(--text-sm);
  }
  .breakdown li {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.25rem;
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
