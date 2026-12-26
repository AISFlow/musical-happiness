<!--
  What of the knowledge graph is shown (logic/graph-filter.ts): a chip for
  each kind of node it has, with how many and in its color, only what nothing
  links or only what much does, and only what the search names with what is one
  link from it; and what is shown, counted. The chips narrow the graph that
  was read, at once, and go by the links it holds: where those are not all
  there are (`partial`), the bar says so.

  On a phone, and on a low screen, the chips are behind a button, for the
  picture to have the room; the counts are always seen.
-->
<script lang="ts">
  import ListFilterIcon from '@lucide/svelte/icons/list-filter';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    EVERYTHING,
    narrows,
    type GraphLinks,
    type GraphNarrowing,
    type GraphStats,
  } from '$lib/logic/graph-filter.ts';
  import type { GraphNodeKind } from '$lib/state/graph-types.ts';

  import { KIND_FILLS } from './graph.ts';
  import { KIND_NAMES } from './texts.ts';

  interface Props {
    kinds: readonly { kind: GraphNodeKind; count: number }[];
    narrowing: GraphNarrowing;
    stats: GraphStats;
    /** How many nodes the search names; none while nothing is searched for. */
    matches: number | undefined;
    /** Whether the graph read is a part of the workspace's: a node may have links it does not hold. */
    partial: boolean;
    onNarrow: (narrowing: GraphNarrowing) => void;
  }

  let { kinds, narrowing, stats, matches, partial, onNarrow }: Props = $props();

  const uid = $props.id();
  let open = $state(false);
  const chosen = $derived(
    narrowing.kinds.size + (narrowing.links === 'any' ? 0 : 1) + (narrowing.isolated ? 1 : 0),
  );

  function toggleKind(kind: GraphNodeKind): void {
    const { kinds: now } = narrowing;
    const next = now.has(kind) ? [...now].filter((each) => each !== kind) : [...now, kind];
    onNarrow({ ...narrowing, kinds: new Set(next) });
  }

  /** Nothing is without a link and much linked: the one takes the place of the other. */
  function toggleLinks(links: GraphLinks): void {
    onNarrow({ ...narrowing, links: narrowing.links === links ? 'any' : links });
  }
</script>

<div class="bar" data-testid="graph-filter-bar" data-open={open ? '' : undefined}>
  <button
    type="button"
    class="chip more"
    aria-expanded={open}
    aria-controls="{uid}-chips"
    data-testid="graph-filter-more"
    onclick={() => {
      open = !open;
    }}
  >
    <ListFilterIcon aria-hidden="true" />
    {m.graph_narrow()}
    {#if chosen > 0}<span class="count">{chosen}</span>{/if}
  </button>
  <div id="{uid}-chips" class="chips" role="group" aria-label={m.graph_narrow()}>
    {#each kinds as { kind, count } (kind)}
      <button
        type="button"
        class="chip"
        aria-pressed={narrowing.kinds.has(kind)}
        data-testid="graph-kind-{kind}"
        onclick={() => {
          toggleKind(kind);
        }}
      >
        <span class="dot" style:background={KIND_FILLS[kind]} aria-hidden="true"></span>
        {KIND_NAMES[kind]()}
        <span class="count">{count}</span>
      </button>
    {/each}
    <span class="rule" aria-hidden="true"></span>
    <button
      type="button"
      class="chip"
      aria-pressed={narrowing.links === 'orphans'}
      title={m.graph_orphans_hint()}
      aria-describedby={partial ? `${uid}-partial` : undefined}
      data-testid="graph-orphans"
      onclick={() => {
        toggleLinks('orphans');
      }}
    >
      {m.graph_orphans()}
    </button>
    <button
      type="button"
      class="chip"
      aria-pressed={narrowing.links === 'hubs'}
      title={m.graph_hubs_hint()}
      aria-describedby={partial ? `${uid}-partial` : undefined}
      data-testid="graph-hubs"
      onclick={() => {
        toggleLinks('hubs');
      }}
    >
      {m.graph_hubs()}
    </button>
    <button
      type="button"
      class="chip"
      aria-pressed={narrowing.isolated}
      disabled={matches === undefined}
      title={m.graph_isolate_hint()}
      data-testid="graph-isolate"
      onclick={() => {
        onNarrow({ ...narrowing, isolated: !narrowing.isolated });
      }}
    >
      {m.graph_isolate()}
    </button>
    {#if narrows(narrowing)}
      <button
        type="button"
        class="clear"
        data-testid="graph-narrow-clear"
        onclick={() => {
          onNarrow({ ...EVERYTHING, search: narrowing.search });
        }}
      >
        {m.graph_narrow_clear()}
      </button>
    {/if}
  </div>
  {#if partial}
    <p id="{uid}-partial" class="partial" data-testid="graph-partial">{m.graph_partial()}</p>
  {/if}
  <p class="stats" role="status" data-testid="graph-stats">
    {#if matches !== undefined}<span class="found">{m.graph_matches({ count: matches })}</span>{/if}
    {m.graph_stats({
      visible: stats.visible,
      total: stats.total,
      edges: stats.edges,
      orphans: stats.orphans,
    })}
  </p>
</div>

<style>
  /* Its own rules, not the utilities': the boot's style sheet stays as it is. */
  .bar,
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.375rem;
    min-width: 0;
  }
  .bar {
    flex: none;
    border-block-end: 1px solid var(--border);
    padding: 0.375rem 0.75rem;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    min-height: 1.75rem;
    border: 1px solid var(--border);
    border-radius: 9999px;
    padding: 0 0.625rem;
    background: var(--background);
    color: var(--foreground);
    font-size: 0.8125rem;
    white-space: nowrap;
    cursor: pointer;
  }
  .chip:hover:not(:disabled) {
    background: var(--muted);
  }
  .chip[aria-pressed='true'] {
    border-color: var(--primary);
    background: var(--accent);
    font-weight: 500;
  }
  .chip:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .chip :global(svg) {
    width: 1rem;
    height: 1rem;
  }
  .more {
    display: none;
  }
  .count {
    color: var(--muted-foreground);
    font-variant-numeric: tabular-nums;
  }
  .dot {
    width: 0.5rem;
    height: 0.5rem;
    flex: none;
    border-radius: 9999px;
  }
  .rule {
    width: 1px;
    height: 1.25rem;
    margin-inline: 0.125rem;
    background: var(--border);
  }
  .clear {
    min-height: 1.75rem;
    padding: 0 0.5rem;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
    text-decoration: underline;
    text-underline-offset: 2px;
    cursor: pointer;
  }
  .clear:hover {
    color: var(--foreground);
  }
  .chip:focus-visible,
  .clear:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .partial {
    margin: 0;
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }
  .stats {
    margin: 0 0 0 auto;
    border-radius: 9999px;
    padding: 0.125rem 0.625rem;
    background: var(--muted);
    color: var(--muted-foreground);
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }
  .found {
    color: var(--foreground);
    font-weight: 500;
  }
  .found::after {
    content: ' · ';
  }
  @media (max-width: 47.99rem), (max-height: 30rem) {
    .more {
      display: inline-flex;
    }
    .bar:not([data-open]) .chips {
      display: none;
    }
    .chips {
      order: 1;
      flex: 1 1 100%;
    }
    .rule {
      display: none;
    }
  }
  /* A finger's room, for a finger and for the reader who chose it. */
  :global([data-density='comfortable']) .bar :is(.chip, .clear) {
    min-height: 2.75rem;
  }
  @media (pointer: coarse) {
    .bar :is(.chip, .clear) {
      min-height: 2.75rem;
    }
  }
</style>
