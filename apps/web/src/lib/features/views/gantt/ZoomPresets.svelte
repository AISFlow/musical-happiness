<!--
  The zooms of a Gantt chart by name, one press each. The buttons beside them
  walk the steps a view stores; quarters are only here, as they are the
  reader's for the visit (logic/gantt.ts, `ChartZoom`).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { CHART_ZOOMS, type ChartZoom } from '$lib/logic/gantt.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    zoom: ChartZoom;
    onzoom: (zoom: ChartZoom) => void;
  }

  let { zoom, onzoom }: Props = $props();

  const NAMES: Record<ChartZoom, () => string> = {
    day: m.gantt_preset_day,
    week: m.gantt_preset_week,
    month: m.gantt_preset_month,
    quarter: m.gantt_preset_quarter,
  };
</script>

<div
  role="group"
  aria-label={m.gantt_zoom_presets()}
  data-testid="gantt-presets"
  class="flex shrink-0 rounded-md border p-0.5 roomy:border-0 roomy:p-0"
>
  {#each CHART_ZOOMS as choice (choice)}
    <Button
      variant={zoom === choice ? 'secondary' : 'ghost'}
      size="sm"
      aria-pressed={zoom === choice}
      data-preset={choice}
      class="h-7 px-2 active:not-aria-[haspopup]:translate-y-0 roomy:h-touch roomy:min-w-touch roomy:px-2"
      onclick={() => {
        onzoom(choice);
      }}
    >
      {NAMES[choice]()}
    </Button>
  {/each}
</div>
