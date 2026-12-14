<!--
  Tab 7 of `/admin`: cookieless, de-identified daily product statistics for the
  last 30 days (selectable 7 / 30 / 90). Any cell suppressed by primary or
  secondary suppression on the server (`count: null`) is rendered as
  `— (Suppressed)`. No identifiers, addresses, emails, or diary rows ever appear.
-->
<script lang="ts">
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';

  import { PRODUCT_STATS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
  import type { ProductStatBucket, ProductStatMetric } from '$lib/state/plan-types.ts';
  import { tierName } from '$lib/state/plan-words.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { operatorErrorMessage } from './operator-export.ts';

  interface Props {
    store: OperatorAdminStore;
    locale: string;
  }

  let { store, locale }: Props = $props();

  const uid = $props.id();
  const plans = $derived(store.plans);
  const counts = $derived(new Intl.NumberFormat(locale));

  const METRIC_LABELS: Record<ProductStatMetric, () => string> = {
    orgs_by_tier: m.operator_stats_metric_orgs_by_tier,
    storage_utilization: m.operator_stats_metric_storage_utilization,
    forms_utilization: m.operator_stats_metric_forms_utilization,
    mail_utilization: m.operator_stats_metric_mail_utilization,
    active_orgs_forms: m.operator_stats_metric_active_orgs_forms,
    active_orgs_mcp: m.operator_stats_metric_active_orgs_mcp,
    active_orgs_webdav: m.operator_stats_metric_active_orgs_webdav,
    edu_conversions: m.operator_stats_metric_edu_conversions,
  };

  const METRICS = Object.keys(METRIC_LABELS) as ProductStatMetric[];
  const WINDOWS = [7, 30, 90] as const;

  let metricFilter = $state<'all' | ProductStatMetric>('all');

  const threshold = $derived(
    plans.stats?.suppressionThreshold ?? PRODUCT_STATS.suppressionThreshold,
  );
  const problem = $derived(plans.statsError ? operatorErrorMessage(plans.statsError) : '');

  const visibleRows = $derived.by(() => {
    const rows = plans.stats?.rows ?? [];
    if (metricFilter === 'all') return rows;
    return rows.filter((row) => row.metric === metricFilter);
  });

  function bucketLabel(bucket: ProductStatBucket): string {
    switch (bucket) {
      case 'free':
      case 'edu':
      case 'edu_pro':
      case 'team':
      case 'team_pro':
      case 'enterprise':
        return tierName(bucket);
      case '0_25':
        return '0–25%';
      case '25_50':
        return '25–50%';
      case '50_75':
        return '50–75%';
      case '75_90':
        return '75–90%';
      case '90_100':
        return '90–100%';
      case 'over_100':
        return m.operator_stats_bucket_over_100();
      case 'all':
        return m.operator_stats_bucket_all();
    }
  }
</script>

<div class="grid gap-6" data-testid="operator-stats-tab">
  <section class="grid gap-4 rounded-lg border bg-card p-5" aria-labelledby="{uid}-title">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="grid gap-1">
        <h2 id="{uid}-title" class="text-base font-semibold">{m.operator_stats_title()}</h2>
        <p class="text-xs text-muted-foreground" data-testid="operator-stats-description">
          {m.operator_stats_description({ k: String(threshold) })}
        </p>
      </div>
      <Button
        type="button"
        size="sm"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={plans.statsLoading}
        data-testid="operator-stats-refresh"
        onclick={() => void plans.loadStats(plans.statsDays)}
      >
        <RefreshCwIcon class="size-3.5" aria-hidden="true" />
        <span>{m.operator_refresh()}</span>
      </Button>
    </div>

    <div class="flex flex-wrap items-end gap-3">
      <div class="grid gap-1.5">
        <Label for="{uid}-window">{m.operator_stats_window()}</Label>
        <select
          id="{uid}-window"
          class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
          value={String(plans.statsDays)}
          disabled={plans.statsLoading}
          data-testid="operator-stats-window"
          onchange={(event) => {
            void plans.loadStats(Number(event.currentTarget.value));
          }}
        >
          {#each WINDOWS as days (days)}
            <option value={String(days)}>{m.operator_stats_days({ days: String(days) })}</option>
          {/each}
        </select>
      </div>
      <div class="grid gap-1.5">
        <Label for="{uid}-metric">{m.operator_stats_metric()}</Label>
        <select
          id="{uid}-metric"
          class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
          value={metricFilter}
          data-testid="operator-stats-metric"
          onchange={(event) => {
            metricFilter = event.currentTarget.value as 'all' | ProductStatMetric;
          }}
        >
          <option value="all">{m.operator_stats_all_metrics()}</option>
          {#each METRICS as metric (metric)}
            <option value={metric}>{METRIC_LABELS[metric]()}</option>
          {/each}
        </select>
      </div>
    </div>

    {#if problem}
      <p class="text-sm text-destructive" role="alert" data-testid="operator-stats-problem">
        {problem}
      </p>
    {/if}

    <div class="overflow-x-auto rounded-md border" style="-webkit-overflow-scrolling: touch">
      <table class="w-full border-collapse text-left text-xs" data-testid="operator-stats-table">
        <thead class="border-b bg-muted/50 text-muted-foreground">
          <tr>
            <th class="px-3 py-2 font-medium">{m.operator_stats_col_day()}</th>
            <th class="px-3 py-2 font-medium">{m.operator_stats_col_metric()}</th>
            <th class="px-3 py-2 font-medium">{m.operator_stats_col_bucket()}</th>
            <th class="px-3 py-2 font-medium">{m.operator_stats_col_count()}</th>
          </tr>
        </thead>
        <tbody class="divide-y" data-testid="operator-stats-rows">
          {#if visibleRows.length === 0}
            {#if plans.statsLoading}
              {#each [1, 2, 3] as row (row)}
                <tr aria-hidden="true">
                  <td colspan="4" class="px-3 py-2.5">
                    <div class="operator-skeleton-bar operator-skeleton-w65 animate-pulse"></div>
                  </td>
                </tr>
              {/each}
              <tr class="sr-only">
                <td colspan="4">{m.operator_loading()}</td>
              </tr>
            {:else}
              <tr>
                <td colspan="4" class="px-3 py-4 text-center text-muted-foreground">
                  {m.operator_stats_empty()}
                </td>
              </tr>
            {/if}
          {:else}
            {#each visibleRows as row (`${row.day}:${row.metric}:${row.bucket}`)}
              <tr>
                <td class="px-3 py-2 font-mono whitespace-nowrap">{row.day}</td>
                <td class="px-3 py-2 whitespace-nowrap">{METRIC_LABELS[row.metric]()}</td>
                <td class="px-3 py-2 whitespace-nowrap">{bucketLabel(row.bucket)}</td>
                <td class="px-3 py-2 whitespace-nowrap tabular-nums">
                  {#if row.count === null}
                    <span class="text-muted-foreground" data-testid="operator-stats-suppressed">
                      {m.operator_stats_suppressed()}
                    </span>
                  {:else}
                    {counts.format(row.count)}
                  {/if}
                </td>
              </tr>
            {/each}
          {/if}
        </tbody>
      </table>
    </div>
  </section>
</div>
