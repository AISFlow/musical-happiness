<!--
  "New" in the folded layout: a round button at the bottom of the board,
  where a thumb is. Placed against the box of the board page; it stays
  clear of the home indicator and rides on top of the on-screen keyboard.
  The lists of the views end `--fab-room` (the board page's) below their
  last card, which then scrolls clear of it; a table's last rows scroll
  above its summary row, which stays at the bottom, under this button (the
  row is `z-20`): where they meet, a press is the button's.
-->
<script lang="ts">
  import PlusIcon from '@lucide/svelte/icons/plus';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';
  import * as Tooltip from '$lib/ui/tooltip/index.js';

  interface Props {
    onAddCard: () => void;
  }

  let { onAddCard }: Props = $props();
</script>

<Tooltip.Tip text={m['ViewHeader.new']()}>
  {#snippet child({ props: tipProps }: { props: Record<string, unknown> })}
    <Button
      aria-label={m['ViewHeader.new']()}
      data-testid="new-card"
      data-round
      class="absolute right-4 bottom-[calc(1rem+var(--safe-bottom)+var(--keyboard))] z-30 size-14 rounded-full shadow-lg"
      {...Tooltip.mergeTipProps(tipProps, { onclick: onAddCard })}
    >
      <PlusIcon class="size-6" />
    </Button>
  {/snippet}
</Tooltip.Tip>
