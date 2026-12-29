<!--
  Above the goals: the period they are of, the pills of the four lights with
  how many goals each has, a search of their words, and a new goal. "All"
  clears the light, and the pace chosen under the toolbar with it.
-->
<script lang="ts">
  import PlusIcon from '@lucide/svelte/icons/plus';

  import { SEARCH } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { STATUS_PILLS, searchWords } from '$lib/logic/goal-view.ts';
  import type { CheckinStatus } from '$lib/state/goal-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { statusLabel } from './goal-labels.ts';

  interface Props {
    periods: readonly string[];
    period: string | undefined;
    status: CheckinStatus | undefined;
    /** Whether the goals are narrowed to one pace too (`GoalPaceStrip`). */
    paced: boolean;
    includeArchived: boolean;
    counts: Readonly<Record<CheckinStatus, number>>;
    activeCount: number;
    activeLimit: number;
    onPeriod: (period: string | undefined) => void;
    onStatus: (status: CheckinStatus | undefined) => void;
    /** Every light and every pace again. */
    onAll: () => void;
    onIncludeArchived: (includeArchived: boolean) => void;
    onSearch: (words: string) => void;
    onNew: () => void;
  }

  let {
    periods,
    period,
    status,
    paced,
    includeArchived,
    counts,
    activeCount,
    activeLimit,
    onPeriod,
    onStatus,
    onAll,
    onIncludeArchived,
    onSearch,
    onNew,
  }: Props = $props();

  const uid = $props.id();
  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => () => {
    clearTimeout(timer);
  });

  function searchSoon(words: string): void {
    clearTimeout(timer);
    timer = setTimeout(() => {
      onSearch(searchWords(words));
    }, 250);
  }
</script>

<div class="toolbar" data-testid="goals-toolbar">
  <div class="row">
    <h1 id="{uid}-heading">{m.goals_title()}</h1>
    <span class="count">{m.goals_active_count({ count: activeCount, limit: activeLimit })}</span>
    <Button
      class="ml-auto roomy:min-h-touch"
      disabled={activeCount >= activeLimit}
      onclick={onNew}
      data-testid="goals-new"
    >
      <PlusIcon class="size-4" aria-hidden="true" />
      {m.goals_new()}
    </Button>
  </div>
  <div class="row">
    <label class="period">
      <span class="sr-only">{m.goals_period_label()}</span>
      <select
        value={period ?? ''}
        data-testid="goals-period"
        onchange={(event) => {
          onPeriod(event.currentTarget.value || undefined);
        }}
      >
        <option value="">{m.goals_period_all()}</option>
        {#each periods as one (one)}
          <option value={one}>{one}</option>
        {/each}
      </select>
    </label>
    <input
      type="search"
      class="search"
      maxlength={SEARCH.goalQueryMaxChars}
      placeholder={m.goals_search()}
      aria-label={m.goals_search()}
      data-testid="goals-search"
      oninput={(event) => {
        searchSoon(event.currentTarget.value);
      }}
    />
    <button
      type="button"
      class="pill"
      aria-pressed={includeArchived}
      data-testid="goals-include-archived"
      onclick={() => {
        onIncludeArchived(!includeArchived);
      }}
    >
      {m.goals_include_archived()}
    </button>
  </div>
  <div class="pills" role="group" aria-label={m.goals_status_filter()}>
    <button
      type="button"
      class="pill"
      aria-pressed={status === undefined && !paced}
      data-testid="goals-all"
      onclick={onAll}
    >
      {m.goals_status_all()}
    </button>
    {#each STATUS_PILLS as light (light)}
      <button
        type="button"
        class="pill"
        data-status={light}
        aria-pressed={status === light}
        data-testid="goals-pill"
        onclick={() => {
          onStatus(status === light ? undefined : light);
        }}
      >
        <span class="dot" aria-hidden="true"></span>
        {statusLabel(light)}
        <span class="n">{counts[light]}</span>
      </button>
    {/each}
  </div>
</div>

<style>
  .toolbar {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.625rem;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 0.75rem;
  }
  h1 {
    margin: 0;
    font-size: 1.25rem;
    font-weight: 600;
  }
  .count {
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .period {
    min-width: 0;
    max-width: 100%;
  }
  .period select,
  .search {
    min-height: 2.75rem;
    padding: 0 0.625rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius);
    background: var(--background);
    font-size: var(--text-base);
  }
  @media (pointer: fine) and (min-width: 48rem) {
    .period select,
    .search {
      font-size: var(--text-sm);
    }
  }
  .period select {
    width: 100%;
    min-width: 0;
    max-width: 100%;
  }
  .search {
    flex: 1;
    min-width: min(10rem, 100%);
  }
  .pills {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
  }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    min-height: 2.75rem;
    padding: 0 0.875rem;
    border: 1px solid var(--border);
    border-radius: 999px;
    font-size: 0.875rem;
  }
  .pill[aria-pressed='true'] {
    border-color: var(--primary);
    background: var(--primary);
    color: var(--primary-foreground);
  }
  .pill:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .dot {
    flex: 0 0 auto;
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 999px;
  }
  [data-status='on_track'] .dot {
    background: var(--option-green);
  }
  [data-status='at_risk'] .dot {
    background: var(--option-yellow);
  }
  [data-status='off_track'] .dot {
    background: var(--option-red);
  }
  [data-status='achieved'] .dot {
    background: var(--option-blue);
  }
  .n {
    font-variant-numeric: tabular-nums;
    opacity: 0.75;
  }
</style>
