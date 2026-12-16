<!--
  Collapsible card activity disclosure inside `CardContent.svelte`.
  Keeps `CardActivityPanel.svelte` and `activity-text.ts` out of `CardDialog`
  until the reader expands Activity (or hovers/focuses the trigger).
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const cardActivityPanelChunk = new LazyChunk(() => import('./CardActivityPanel.svelte'));
</script>

<script lang="ts">
  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';

  import LazySurface from '$lib/components/lazy-dialog/LazySurface.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CardSummary } from '$lib/state/backend.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    board: BoardStore;
    card: CardSummary;
  }

  let { board, card }: Props = $props();

  const uid = $props.id();
  let open = $state(false);
  let visited = $state(false);

  function toggle(): void {
    open = !open;
    if (open) {
      visited = true;
      cardActivityPanelChunk.ensure();
    }
  }
</script>

<section
  aria-labelledby="{uid}-heading"
  class="flex flex-col gap-3 border-t pt-3"
  data-testid="card-activity"
>
  <h3 id="{uid}-heading" class="font-semibold">
    <Button
      variant="ghost"
      class="-ml-2 min-h-touch gap-1.5 px-2 text-base font-semibold"
      aria-expanded={open}
      aria-controls="{uid}-lines"
      onpointerenter={() => {
        cardActivityPanelChunk.prefetch();
      }}
      onfocus={() => {
        cardActivityPanelChunk.prefetch();
      }}
      onclick={toggle}
    >
      <ChevronRightIcon
        class={['size-4 transition-transform', open && 'rotate-90']}
        aria-hidden="true"
      />
      {m.card_activity()}
    </Button>
  </h3>
  {#if visited}
    {#if open || cardActivityPanelChunk.value}
      <LazySurface chunk={cardActivityPanelChunk}>
        {#snippet children(CardActivityPanel)}
          <CardActivityPanel {board} {card} {open} panelId="{uid}-lines" />
        {/snippet}
      </LazySurface>
    {/if}
  {/if}
</section>
