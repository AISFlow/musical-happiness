<!--
  How long the open cards have waited: since the last edit, or since each was
  made (a choice); the median and the 85th percentile; and how many cards fall
  in each of five bands of days, a band listing its cards, the longest waiting
  first. Under it, the parts of the property the cards are counted by, the one
  that has stood still the longest first and named the bottleneck: its stale
  cards can be listed, and an editor can narrow the view to it. The groups are
  always read by the last edit, whatever the bands count from.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';

  import ListFilterIcon from '@lucide/svelte/icons/list-filter';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Badge } from '$lib/ui/badge/index.js';

  import BarChart from './BarChart.svelte';
  import ChartSection from './ChartSection.svelte';
  import ChoiceButtons from './ChoiceButtons.svelte';
  import { STALE_DAYS, type AgeMeasure, type AgingGroup } from './insights-aging.ts';
  import {
    AGE_MEASURES,
    bandLabel,
    bottleneckLines,
    measureLabel,
    spreadLine,
    staleLabel,
  } from './insights-aging-texts.ts';
  import {
    STALE_PART,
    type Drill,
    type InsightsState,
    type SectionId,
  } from './insights-state.svelte.ts';
  import type { Formats } from './insights-texts.ts';

  interface Props {
    insights: InsightsState;
    format: Formats;
    drillOf: Snippet<[SectionId]>;
    /** Saves the chart, with what is said of it under the drawing. */
    onDownload: (svg: SVGSVGElement, title: string, caption: string[]) => void;
    /** What narrows the view to a part of the cards; none where the reader or a filter cannot. */
    onFilter: (part: Pick<Drill, 'cardIds' | 'filters'>) => (() => void) | undefined;
  }

  let { insights, format, drillOf, onDownload, onFilter }: Props = $props();

  let svg = $state<SVGSVGElement | undefined>(undefined);

  const aging = $derived(insights.aging);
  const spread = $derived(aging?.[insights.ageBy]);
  const title = $derived(`${m.insights_aging()} · ${measureLabel(insights.ageBy)}`);
  const measures = AGE_MEASURES.map((value) => ({
    value,
    label: measureLabel(value),
    testId: `insights-aging-${value}`,
  }));
  const chosen = $derived(insights.selection?.section === 'aging' ? insights.selection : undefined);

  function describe(key: string): string {
    const band = spread?.bands.find((one) => one.id === key);
    if (!band || !aging) return key;
    return m.insights_mark({
      label: bandLabel(band.id),
      count: format.count(band.cardIds.length),
      share: format.percent(band.cardIds.length / aging.days.size),
    });
  }

  const filterOf = (group: AgingGroup): (() => void) | undefined =>
    group.filter && onFilter({ cardIds: group.cardIds, filters: [group.filter] });
</script>

{#snippet controls()}
  <ChoiceButtons
    label={m.insights_aging_by()}
    choices={measures}
    value={insights.ageBy}
    onchange={(measure: AgeMeasure) => {
      insights.countAgeFrom(measure);
    }}
  />
{/snippet}

{#snippet row(group: AgingGroup)}
  {@const narrow = filterOf(group)}
  <tr data-group={group.key}>
    <th scope="row">
      <span class="swatch" style:background="var(--{group.color})"></span>
      {group.label}
      {#if group === aging?.bottleneck}
        <Badge variant="destructive" data-testid="insights-bottleneck">
          {m.insights_aging_bottleneck()}
        </Badge>
      {/if}
    </th>
    <td class="num">{format.count(group.count)}</td>
    <td class="num">{format.days(group.median)}</td>
    <td class="num">
      {#if group.stale.length === 0}
        {format.count(0)}
      {:else}
        <button
          type="button"
          class="stale"
          aria-pressed={chosen?.part === STALE_PART && chosen.key === group.key}
          aria-label={m.insights_aging_stale({
            group: group.label,
            days: String(STALE_DAYS),
            count: format.count(group.stale.length),
          })}
          data-testid="insights-aging-stale"
          onclick={() => {
            insights.choose('aging', group.key, STALE_PART);
          }}
        >
          {format.count(group.stale.length)}
        </button>
      {/if}
    </td>
    <td class="act">
      {#if narrow}
        <IconButton
          label={m.insights_aging_filter({ group: group.label })}
          data-testid="insights-aging-filter"
          onclick={narrow}
        >
          <ListFilterIcon />
        </IconButton>
      {/if}
    </td>
  </tr>
{/snippet}

{#if aging && spread}
  <ChartSection
    title={m.insights_aging()}
    testId="insights-aging"
    {controls}
    onDownload={() => {
      if (!svg) return;
      const said = [spreadLine(aging, insights.ageBy, format), ...bottleneckLines(aging, format)];
      onDownload(svg, title, said);
    }}
  >
    <p class="text-sm text-muted-foreground">{m.insights_aging_lead()}</p>
    <dl class="tiles" data-testid="insights-aging-spread">
      <div class="tile" data-kpi="p50">
        <dt class="text-sm text-muted-foreground">{m.insights_stat_median()}</dt>
        <dd class="value">{format.days(spread.p50)}</dd>
      </div>
      <div class="tile" data-kpi="p85">
        <dt class="text-sm text-muted-foreground">{m.insights_aging_p85()}</dt>
        <dd class="value">{format.days(spread.p85)}</dd>
      </div>
    </dl>
    <BarChart
      bind:svg
      rows={insights.ageBars}
      label={title}
      describe={(key: string) => describe(key)}
      count={format.count}
      selected={chosen?.part === undefined ? chosen?.key : undefined}
      hint={m.insights_readout_hint()}
      testId="insights-aging-bars"
      onSelect={(key: string) => {
        insights.choose('aging', key);
      }}
    />
    <!-- Under what was pressed: a band of the chart, or a group of the table. -->
    {#if chosen?.part === undefined}{@render drillOf('aging')}{/if}
    {#if aging.doneLeftOut > 0}
      <p class="text-sm text-muted-foreground" data-testid="insights-aging-done">
        {m.insights_deadlines_done({ count: format.count(aging.doneLeftOut) })}
      </p>
    {/if}
    {#if aging.property && aging.groups.length > 0}
      <div class="scroll" data-testid="insights-aging-groups">
        <table class="text-sm">
          <caption class="text-sm text-muted-foreground">
            {m.insights_aging_groups({ property: aging.property.name })}
          </caption>
          <thead>
            <tr>
              <th scope="col">{aging.property.name}</th>
              <th scope="col" class="num">{m.insights_count()}</th>
              <th scope="col" class="num">{m.insights_aging_median()}</th>
              <th scope="col" class="num">{staleLabel()}</th>
              <td></td>
            </tr>
          </thead>
          <tbody>
            {#each aging.groups as group (group.key)}
              {@render row(group)}
            {/each}
          </tbody>
        </table>
      </div>
      {#if chosen?.part !== undefined}{@render drillOf('aging')}{/if}
    {/if}
  </ChartSection>
{/if}

<style>
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(8.5rem, 100%), 1fr));
    gap: 0.5rem;
  }
  .tile {
    min-width: 0;
    padding: 0.5rem 0.75rem;
    border-radius: 0.625rem;
    background: var(--muted);
    overflow-wrap: anywhere;
  }
  .value {
    font-size: 1.25rem;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .scroll {
    min-width: 0;
    max-width: 100%;
    overflow-x: auto;
    overscroll-behavior-x: contain;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  caption {
    padding-bottom: 0.25rem;
    text-align: start;
  }
  th,
  td {
    padding: 0.25rem 0.375rem;
    border-bottom: 1px solid var(--border);
    font-weight: 500;
    text-align: start;
  }
  thead th {
    color: var(--muted-foreground);
    vertical-align: bottom;
  }
  tbody th {
    min-width: 6rem;
    overflow-wrap: anywhere;
  }
  /* The dialog lets a long word break anywhere: a column's heading breaks between words alone. */
  .num {
    overflow-wrap: normal;
    text-align: end;
    font-variant-numeric: tabular-nums;
    word-break: keep-all;
  }
  td.num {
    white-space: nowrap;
  }
  .act {
    width: 2.75rem;
    padding: 0;
  }
  .swatch {
    display: inline-block;
    width: 0.625rem;
    height: 0.625rem;
    margin-inline-end: 0.375rem;
    border-radius: 2px;
    box-shadow: inset 0 0 0 1px var(--border);
  }
  .stale {
    min-width: 2.75rem;
    min-height: 2.75rem;
    border-radius: 0.5rem;
    color: var(--primary);
    font-weight: 600;
    text-decoration: underline;
    text-underline-offset: 0.2em;
  }
  .stale:hover,
  .stale[aria-pressed='true'] {
    background: var(--accent);
  }
  .stale:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
</style>
