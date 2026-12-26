<!--
  What of the board asks for attention: how much is done and how much of it
  lately, the open cards that are overdue, due within three days or named to
  nobody (each group a line that opens the list of its cards), and who holds
  how many open and done cards. A card listed opens on the board where the
  caller opens cards (`onOpen`); else its line only says it. The date and the
  person property are those chosen for the deadlines and the workload, further
  down: a line names them.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';

  import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';

  import { m } from '$lib/i18n/paraglide/messages.js';

  import BarChart from './BarChart.svelte';
  import ChartSection from './ChartSection.svelte';
  import type { AttentionCard, AttentionGroup, AttentionId } from './insights-attention.ts';
  import { doneByRuleOf } from './insights-math.ts';
  import { dueText } from './insights-report.ts';
  import type { InsightsState, SectionId } from './insights-state.svelte.ts';
  import { attentionLabel, flowLines, loadLabel, readBy, type Formats } from './insights-texts.ts';

  interface Props {
    insights: InsightsState;
    format: Formats;
    drillOf: Snippet<[SectionId]>;
    onDownload: (svg: SVGSVGElement, title: string) => void;
    onOpen?: ((cardId: string) => void) | undefined;
  }

  let { insights, format, drillOf, onDownload, onOpen }: Props = $props();

  const uid = $props.id();
  let svg = $state<SVGSVGElement | undefined>(undefined);
  /** The groups whose cards are listed: none at first, and none again for the insights of another view. */
  const noneOf = (_insights: InsightsState): Partial<Record<AttentionId, boolean>> => ({});
  let listed = $derived(noneOf(insights));

  const attention = $derived(insights.attention);
  const load = $derived(insights.load);
  const flow = $derived(insights.throughput ? flowLines(insights.throughput, format) : []);
  /** Overdue cards done by their status, which the counts by deadline keep on a board with no rule. */
  const doneOverdue = $derived(
    doneByRuleOf(insights.source.board) ? 0 : (attention?.doneOverdue ?? 0),
  );
  const loadTitle = $derived(
    m.insights_chart_label({ title: m.insights_load(), property: load?.person.name ?? '' }),
  );
  const selected = $derived.by(() => {
    const selection = insights.selection;
    if (selection?.section !== 'load') return undefined;
    return selection.part === undefined ? selection.key : `${selection.key}/${selection.part}`;
  });

  function describe(rowKey: string, partKey?: string): string {
    const row = load?.rows.find((one) => one.key === rowKey);
    if (!row) return rowKey;
    const total = row.open.length + row.done.length;
    const share = (count: number) => format.percent(total === 0 ? 0 : count / total);
    const part = (key: 'open' | 'done') =>
      m.insights_mark({
        label: loadLabel(key),
        count: format.count(row[key].length),
        share: share(row[key].length),
      });
    if (partKey === 'open' || partKey === 'done') return `${row.label} · ${part(partKey)}`;
    return `${row.label} — ${part('open')}, ${part('done')}`;
  }

  /** What is said of a card under its title: when it is due, and whose it is. */
  const about = (card: AttentionCard): string =>
    [dueText(card, format), card.people.join(', ')].filter(Boolean).join(' · ');
</script>

{#snippet words(card: AttentionCard)}
  {@const said = about(card)}
  <span class="title">{card.title || m['KanbanCard.untitled']()}</span>
  {#if said}<span class="text-sm text-muted-foreground">{said}</span>{/if}
{/snippet}

{#snippet head(group: AttentionGroup)}
  <span class="swatch" style:background="var(--{group.color})"></span>
  <span class="title">{attentionLabel(group.id)}</span>
  <span class="count" data-testid="insights-risk-count">{format.count(group.cards.length)}</span>
{/snippet}

{#snippet groupOf(group: AttentionGroup)}
  {@const open = listed[group.id] === true && group.cards.length > 0}
  <li class="group" data-risk={group.id}>
    {#if group.cards.length === 0}
      <div class="line">{@render head(group)}</div>
    {:else}
      <button
        type="button"
        class="line"
        aria-expanded={open}
        aria-controls={open ? `${uid}-${group.id}` : undefined}
        data-testid="insights-risk-toggle"
        onclick={() => {
          listed = { ...listed, [group.id]: !open };
        }}
      >
        {@render head(group)}
        <ChevronDownIcon class="size-4 shrink-0" aria-hidden="true" />
      </button>
    {/if}
    {#if open}
      <ul id="{uid}-{group.id}" class="cards" aria-label={attentionLabel(group.id)}>
        {#each group.cards as card (card.id)}
          <li>
            {#if onOpen}
              <button
                type="button"
                class="card"
                data-testid="insights-risk-card"
                onclick={() => {
                  onOpen(card.id);
                }}
              >
                {@render words(card)}
              </button>
            {:else}
              <div class="card" data-testid="insights-risk-card">{@render words(card)}</div>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </li>
{/snippet}

{#if insights.cards.length > 0 && (attention !== undefined || flow.length > 0)}
  <ChartSection title={m.insights_risk()} testId="insights-risk">
    {#if attention}
      <p class="text-sm text-muted-foreground" data-testid="insights-risk-lead">
        {attention.flagged === 0
          ? m.insights_risk_clear()
          : m.insights_risk_lead({
              count: format.count(attention.flagged),
              open: format.count(attention.open),
            })}
      </p>
      <p class="text-sm text-muted-foreground" data-testid="insights-risk-read">
        {readBy(attention)}
      </p>
      <ul class="groups">
        {#each attention.groups as group (group.id)}
          {@render groupOf(group)}
        {/each}
      </ul>
      {#if doneOverdue > 0}
        <p class="text-sm text-muted-foreground" data-testid="insights-risk-by-status">
          {m.insights_risk_by_status({ count: format.count(doneOverdue) })}
        </p>
      {/if}
    {/if}
    {#if flow.length > 0}
      <dl class="flow" aria-label={m.insights_flow()} data-testid="insights-flow">
        {#each flow as line (line.key)}
          <div data-flow={line.key}>
            <dt class="text-sm text-muted-foreground">{line.label}</dt>
            <dd class="count">{line.value}</dd>
            {#if line.detail}
              <dd class="text-sm text-muted-foreground">{line.detail}</dd>
            {/if}
          </div>
        {/each}
      </dl>
    {/if}
  </ChartSection>
{/if}

{#if load && insights.cards.length > 0}
  <ChartSection
    title={loadTitle}
    testId="insights-load"
    onDownload={() => {
      if (svg) onDownload(svg, loadTitle);
    }}
  >
    <BarChart
      bind:svg
      rows={insights.loadBars}
      legend={insights.loadLegend}
      label={loadTitle}
      {describe}
      count={format.count}
      {selected}
      hint={m.insights_readout_hint_parts()}
      testId="insights-load-bars"
      onSelect={(key: string, part?: string) => {
        insights.choose('load', key, part);
      }}
    />
    {#snippet drill()}
      {@render drillOf('load')}
    {/snippet}
  </ChartSection>
{/if}

<style>
  .groups,
  .cards {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    min-width: 0;
  }
  .groups {
    gap: 0.375rem;
  }
  .group {
    min-width: 0;
    border-radius: 0.625rem;
    background: var(--muted);
  }
  .line {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    width: 100%;
    min-height: 2.75rem;
    padding: 0.5rem 0.75rem;
    border-radius: 0.625rem;
    text-align: start;
  }
  .line :global(svg) {
    transition: rotate 150ms;
  }
  .line[aria-expanded='true'] :global(svg) {
    rotate: 180deg;
  }
  @media (prefers-reduced-motion: reduce) {
    .line :global(svg) {
      transition: none;
    }
  }
  .title {
    flex: 1 1 auto;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .count {
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .swatch {
    flex: none;
    width: 0.75rem;
    height: 0.75rem;
    border-radius: 3px;
    box-shadow: inset 0 0 0 1px var(--input-border);
  }
  .cards {
    max-height: 16rem;
    padding: 0 0.25rem 0.25rem;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  .card {
    display: grid;
    width: 100%;
    min-height: 2.75rem;
    align-content: center;
    padding: 0.375rem 0.5rem;
    border-radius: 0.5rem;
    text-align: start;
    overflow-wrap: anywhere;
  }
  button.line:hover,
  button.card:hover {
    background: var(--accent);
  }
  button:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  .flow {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(10rem, 100%), 1fr));
    gap: 0.5rem 1rem;
  }
</style>
