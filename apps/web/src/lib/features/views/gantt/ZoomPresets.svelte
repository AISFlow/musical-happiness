<!--
  The zooms of a Gantt chart by name, one press each; on a narrow pane one
  button that says the zoom and opens a menu of them. The buttons beside them
  walk the steps a view stores; quarters are only here, as they are the
  reader's for the visit (logic/gantt.ts, `ChartZoom`).
-->
<script lang="ts">
  import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';

  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { CHART_ZOOMS, type ChartZoom } from '$lib/logic/gantt.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    zoom: ChartZoom;
    /** The zoom in words: what the button of the menu is named by. */
    name: string;
    onzoom: (zoom: ChartZoom) => void;
  }

  let { zoom, name, onzoom }: Props = $props();

  const NAMES: Record<ChartZoom, () => string> = {
    day: m.gantt_preset_day,
    week: m.gantt_preset_week,
    month: m.gantt_preset_month,
    quarter: m.gantt_preset_quarter,
  };
  const choices = $derived<MenuAction[]>(
    CHART_ZOOMS.map((choice) => ({
      id: `zoom-${choice}`,
      label: NAMES[choice](),
      checked: zoom === choice,
      run: () => {
        onzoom(choice);
      },
    })),
  );
</script>

<div class="flex shrink-0 @columns/pane:hidden">
  <ActionMenu title={m.gantt_zoom_presets()} actions={choices} align="start">
    {#snippet trigger(props)}
      <Button
        {...props}
        variant="outline"
        aria-label={name}
        data-testid="gantt-zoom-menu"
        class="gap-1 px-2 roomy:h-touch"
      >
        <span>{NAMES[zoom]()}</span>
        <ChevronDownIcon aria-hidden="true" class="text-muted-foreground" />
      </Button>
    {/snippet}
  </ActionMenu>
</div>
<div
  role="group"
  aria-label={m.gantt_zoom_presets()}
  data-testid="gantt-presets"
  class="hidden shrink-0 rounded-md border p-0.5 @columns/pane:flex roomy:border-0 roomy:p-0"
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
