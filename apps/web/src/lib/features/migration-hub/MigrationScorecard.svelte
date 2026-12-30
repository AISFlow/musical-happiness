<!--
  How ready the export is, over the dry run's preview: what it is and whether
  anything is to be looked at first, where it goes, how much there is of it,
  what its notices are about, and how many of its authors are matched to a
  member (not said where authors are not matched: the reader's own space, or
  a workspace of one). A dry run tells of 200 authors and of 200 notices at
  most: a count that may be short of what there is has a "+". None of it
  stands in the way of the import.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { InspectMigrationResponse } from '$lib/state/migration-types.ts';

  import { moduleLabelOf } from './concept-bridge.ts';
  import { countOf, noticeLines, type Scorecard } from './migration-scorecard.ts';

  let { inspection, card }: { inspection: InspectMigrationResponse; card: Scorecard } = $props();

  const statusText = $derived(
    {
      ready: m.migrate_score_ready(),
      review_warnings: m.migrate_score_review(),
      unmapped_authors:
        card.unmappedAuthors > 0
          ? m.migrate_score_unmapped({ count: countOf(card.unmappedAuthors, card.authorsCapped) })
          : m.migrate_score_capped({ count: card.totalAuthors }),
    }[card.status],
  );
  const coverage = $derived.by(() => {
    const { mappedAuthors: mapped, totalAuthors: total, coveragePercent: percent } = card;
    return card.authorsCapped
      ? m.migrate_score_coverage_capped({ mapped, total: countOf(total, true) })
      : m.migrate_score_coverage_value({ mapped, total, percent });
  });
  const lines = $derived(noticeLines(card.notices, card.noticesCapped));
</script>

{#snippet figure(name: string, value: string, testid: string)}
  <div class="flex flex-wrap items-center justify-between gap-2 border-t pt-2">
    <span class="text-muted-foreground">{name}</span>
    <span class="font-semibold text-foreground tabular-nums" data-testid={testid}>{value}</span>
  </div>
{/snippet}

<div
  class="grid gap-2.5 rounded-md bg-muted/30 p-3.5 text-xs"
  role="group"
  aria-label={m.migrate_score_label()}
  data-testid="migration-scorecard"
  data-status={card.status}
>
  <div class="flex flex-wrap items-center justify-between gap-2">
    <span
      class="rounded-md bg-muted px-2.5 py-1 font-medium text-foreground"
      data-testid="migration-detected-product"
    >
      {m.migrate_detected_badge({ product: inspection.sourceProduct })}
    </span>
    <span class="font-semibold text-foreground" role="status" data-testid="migration-score-status">
      {statusText}
    </span>
  </div>

  <div class="flex flex-wrap items-center justify-between gap-2 border-t pt-2">
    <span class="text-muted-foreground">{m.migrate_target_modules()}</span>
    <ul class="flex flex-wrap gap-1.5" data-testid="migration-target-modules">
      {#each inspection.targetModules as mod (mod)}
        <li class="rounded bg-background px-2 py-0.5 font-medium text-foreground">
          {moduleLabelOf(mod)}
        </li>
      {/each}
    </ul>
  </div>

  {@render figure(
    m.migrate_stat_items(),
    m.migrate_stat_items_value({ count: inspection.estimatedItems }),
    'migration-estimated-items',
  )}
  {@render figure(
    m.migrate_stat_attachments(),
    m.migrate_stat_attachments_value({ count: inspection.attachmentCount }),
    'migration-attachment-count',
  )}

  {#if card.matchesAuthors}
    {@render figure(m.migrate_score_coverage(), coverage, 'migration-score-coverage')}
    <div
      role="progressbar"
      aria-label={m.migrate_score_coverage()}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={card.coveragePercent}
      aria-valuetext={coverage}
      class="h-1.5 w-full overflow-hidden rounded-full bg-muted"
    >
      <div
        class="h-full rounded-full bg-primary transition-[width] duration-200 motion-reduce:transition-none"
        style:width="{card.coveragePercent}%"
      ></div>
    </div>
  {/if}

  {#if lines.length > 0}
    <ul
      class="grid gap-1 border-t pt-2 text-muted-foreground"
      data-testid="migration-score-notices"
    >
      {#each lines as line (line.kind)}
        <li class="break-words" data-notice={line.kind}>{line.text}</li>
      {/each}
    </ul>
  {/if}
</div>
