<!-- The mark of how one gets from a stop to the next; a dot where one does not move. -->
<script lang="ts">
  import CarIcon from '@lucide/svelte/icons/car';
  import FootprintsIcon from '@lucide/svelte/icons/footprints';
  import PlaneIcon from '@lucide/svelte/icons/plane';
  import ShipIcon from '@lucide/svelte/icons/ship';
  import TrainFrontIcon from '@lucide/svelte/icons/train-front';

  import type { TripTransitMode } from '$lib/state/trip-types.ts';

  const ICONS = {
    drive: CarIcon,
    walk: FootprintsIcon,
    transit: TrainFrontIcon,
    flight: PlaneIcon,
    ferry: ShipIcon,
  };

  let { mode }: { mode: TripTransitMode } = $props();
  const Icon = $derived(mode === 'none' ? undefined : ICONS[mode]);
</script>

{#if Icon}
  <Icon class="size-3.5 shrink-0" aria-hidden="true" />
{:else}
  <span aria-hidden="true">·</span>
{/if}
