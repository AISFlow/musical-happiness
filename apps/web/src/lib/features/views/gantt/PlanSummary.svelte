<!--
  What the critical path and the baseline come to, in a line between the row of
  tools and the chart; only while one of them is shown. It is read out as it
  changes. Nothing in it takes the focus: the tools are in the row above.
-->
<script lang="ts">
  import { displayDay } from '$lib/logic/format.ts';

  import { planWords, type GanttPlan } from './plan.svelte.ts';

  let { plan, locale }: { plan: GanttPlan; locale: string } = $props();

  const words = $derived(planWords(plan, (day) => displayDay(day, locale)));
</script>

<div role="status" data-testid="gantt-plan" class="shrink-0">
  {#if words.length > 0}
    <p
      class="flex flex-wrap gap-x-4 gap-y-1 border-b px-3 py-1.5 text-xs text-muted-foreground tabular-nums"
    >
      {#each words as word (word)}
        <span>{word}</span>
      {/each}
    </p>
  {/if}
</div>
