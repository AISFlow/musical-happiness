<!--
  What a reader judges the plan of a Gantt chart with, in the row above it: the
  critical path on or off (where the view reads dependencies), a baseline to
  measure the cards against, and the chart as a file. All of it is the reader's
  own: someone who may only read the board has the same tools.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import FlagIcon from '@lucide/svelte/icons/flag';
  import PathIcon from '@lucide/svelte/icons/git-commit-horizontal';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  import type { GanttPlan } from './plan.svelte.ts';

  interface Props {
    plan: GanttPlan;
    /** How many cards the chart shows: none, and there is nothing to save. */
    cards: number;
    onsave: (kind: 'svg' | 'csv') => void;
  }

  let { plan, cards, onsave }: Props = $props();

  const baselineActions = $derived<MenuAction[]>([
    {
      id: 'baseline-take',
      label: plan.baseline ? m.gantt_baseline_retake() : m.gantt_baseline_take(),
      disabled: cards === 0,
      run: plan.take,
    },
    ...(plan.baseline
      ? [{ id: 'baseline-clear', label: m.gantt_baseline_clear(), run: plan.clear }]
      : []),
  ]);
  /** The last card may lose its date while the menu is open: its lines follow, and so does a press. */
  function save(kind: 'svg' | 'csv'): void {
    if (cards > 0) onsave(kind);
  }
  const exportActions = $derived<MenuAction[]>([
    {
      id: 'export-svg',
      label: m.gantt_export_svg(),
      disabled: cards === 0,
      run: () => {
        save('svg');
      },
    },
    {
      id: 'export-csv',
      label: m.gantt_export_csv(),
      disabled: cards === 0,
      run: () => {
        save('csv');
      },
    },
  ]);
</script>

{#if plan.related}
  <Button
    variant={plan.critical ? 'default' : 'outline'}
    data-testid="gantt-critical"
    aria-pressed={plan.critical}
    title={m.gantt_critical_hint()}
    class="min-w-0 shrink gap-1.5 px-2.5 roomy:h-touch roomy:px-3"
    onclick={() => {
      plan.setCritical(!plan.critical);
    }}
  >
    <PathIcon aria-hidden="true" />
    <span class="truncate">{m.gantt_critical_label()}</span>
  </Button>
{/if}
<ActionMenu title={m.gantt_baseline_label()} actions={baselineActions}>
  {#snippet trigger(props)}
    <IconButton
      {...props}
      label={m.gantt_baseline_label()}
      data-testid="gantt-baseline"
      data-taken={plan.baseline ? '' : undefined}
      class={['shrink-0', plan.baseline && 'bg-secondary text-secondary-foreground']}
    >
      <FlagIcon aria-hidden="true" />
    </IconButton>
  {/snippet}
</ActionMenu>
<ActionMenu title={m.gantt_export()} actions={exportActions}>
  {#snippet trigger(props)}
    <IconButton
      {...props}
      label={m.gantt_export()}
      data-testid="gantt-export"
      disabled={cards === 0}
      class="shrink-0"
    >
      <DownloadIcon aria-hidden="true" />
    </IconButton>
  {/snippet}
</ActionMenu>
