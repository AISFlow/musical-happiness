<!--
  The figures of a section in the two years: each item's prior and current
  amount, the change (Δ) and the change in percent, under the unit the
  section names. Only items whose amounts were read in both years show a
  change.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import { formatAmount, formatChange } from './compare/amounts.ts';
  import type { FigureChange } from './compare/figures.ts';

  interface Props {
    figures: readonly FigureChange[];
    unit: string | undefined;
    prior: string;
    current: string;
  }

  let { figures, unit, prior, current }: Props = $props();

  const amount = (figure: FigureChange, side: 'prior' | 'current'): string => {
    const found = figure[side];
    return found ? formatAmount(found.value, figure.decimals) : '—';
  };
</script>

<div class="grid min-w-0 gap-1.5">
  <h4 class="text-sm font-semibold">{m.filing_figures()}</h4>
  {#if unit}
    <p class="text-sm text-muted-foreground">{m.filing_figures_unit({ unit })}</p>
  {/if}
  <div class="figures" data-testid="filing-figures">
    <table>
      <thead>
        <tr>
          <th scope="col">{m.filing_column_item()}</th>
          <th scope="col">{prior}</th>
          <th scope="col">{current}</th>
          <th scope="col">{m.filing_column_change()}</th>
          <th scope="col">{m.filing_column_percent()}</th>
        </tr>
      </thead>
      <tbody>
        {#each figures as figure, index (index)}
          <tr>
            <th scope="row">{figure.label}</th>
            <td>{amount(figure, 'prior')}</td>
            <td>{amount(figure, 'current')}</td>
            <td>
              {figure.change === undefined ? '—' : formatChange(figure.change, figure.decimals)}
            </td>
            <td>{figure.percent === undefined ? '—' : `${formatChange(figure.percent, 1)}%`}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</div>

<style>
  .figures {
    min-width: 0;
    max-width: 100%;
    overflow-x: auto;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.8125rem;
    font-variant-numeric: tabular-nums;
  }

  th,
  td {
    border: 1px solid var(--border);
    padding: 0.25rem 0.5rem;
    text-align: right;
    white-space: nowrap;
  }

  thead th,
  tbody th {
    text-align: left;
    font-weight: 600;
  }

  tbody th {
    font-weight: 400;
    white-space: normal;
    min-width: 8rem;
  }
</style>
