<!--
  One transfer of the stack (Transfers.svelte): what it is doing and how far it
  is, what it did, or why an upload failed and, where it can be, a way to send
  it again. Its button takes an ended one away, and gives one under way up
  once the reader says so (`asking`): a small button at a corner is easily hit.
  One the server holds (`finishing`, an import asked for) has no button: the
  server goes on whatever the page does, so the card says so and waits for how
  it ends. The focus that was on its button, or in the question, stays on the card,
  and goes to the button that comes back when the server lets it go. One whose
  answer was lost (`unanswered`) says the server may still be at it, until dismissed.
-->
<script lang="ts">
  import CircleAlertIcon from '@lucide/svelte/icons/circle-alert';
  import CircleCheckIcon from '@lucide/svelte/icons/circle-check';
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Transfer } from '$lib/state/transfers.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import TransferAsk from './TransferAsk.svelte';
  import {
    failureText,
    noteText,
    progressText,
    stoppable,
    transferLabel,
    underWay,
  } from './transfer-words.ts';

  interface Props {
    transfer: Transfer;
    /** The reader is asked whether to give it up. */
    asking: boolean;
    /** Its button was pressed: one under way is asked about first, an ended one goes. */
    onClose: () => void;
    /** The answer: give it up, or keep it going. */
    onAnswer: (stop: boolean) => void;
    /** A row of a group's list rather than a card of its own. */
    row?: boolean;
  }

  let { transfer, asking, onClose, onAnswer, row = false }: Props = $props();

  const going = $derived(underWay(transfer));
  const stops = $derived(stoppable(transfer));
  const name = $derived(transfer.name || m['Sidebar.untitled-board']());
  const label = $derived(transferLabel(transfer));
  const why = $derived(failureText(transfer));
  const note = $derived(noteText(transfer));
  const progress = $derived(progressText(transfer));

  let item = $state<HTMLLIElement>();
  let line = $state<HTMLParagraphElement>();

  // While the server holds it, its line stands in for the button that went: F8 reaches
  // it, and a focus that was on the button or in the question moves to it. Before those
  // go (`pre`): a focus left there would fall to the page, where Escape closes the dialog
  // under the stack. Out of the order of focus otherwise, a click on it takes none.
  $effect.pre(() => {
    const at = line;
    if (!at || transfer.finishing !== true) return;
    untrack(() => {
      at.tabIndex = -1;
      if (item?.contains(document.activeElement)) at.focus();
    });
  });

  // Let go (it ended, its answer was lost, or it waits for room), its line is out of the
  // order again once its button is back, and a focus on the line goes to that button.
  $effect(() => {
    const at = line;
    if (!at || transfer.finishing === true) return;
    untrack(() => {
      if (!at.hasAttribute('tabindex')) return;
      const focused = document.activeElement === at;
      at.removeAttribute('tabindex');
      if (focused) item?.querySelector<HTMLElement>('[data-close]')?.focus();
    });
  });
</script>

<li
  class={[
    'grid gap-1.5 text-sm',
    row
      ? 'border-t py-2 first:border-t-0'
      : 'pointer-events-auto rounded-md border bg-popover p-3 text-popover-foreground shadow-md max-sm:p-2',
  ]}
  bind:this={item}
  data-transfer={transfer.kind}
  data-id={transfer.id}
  data-finished={transfer.finished ? '' : undefined}
  data-finishing={transfer.finishing ? '' : undefined}
  data-unanswered={transfer.unanswered ? '' : undefined}
  data-failed={transfer.failure}
  data-name={transfer.name}
>
  <div class="flex items-start gap-2">
    {#if transfer.failure}
      <CircleAlertIcon class="mt-0.5 size-4 shrink-0 text-destructive" aria-hidden="true" />
    {:else if transfer.unanswered}
      <CircleAlertIcon class="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
    {:else if transfer.finished}
      <CircleCheckIcon class="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
    {/if}
    <p class="min-w-0 flex-1 [overflow-wrap:anywhere]" title={label} bind:this={line}>
      {label}
    </p>
    {#if !transfer.finishing}
      <IconButton
        label={going ? m.shell_transfer_stop({ name }) : m.shell_transfer_dismiss({ name })}
        class="-my-1 -mr-1 size-6"
        data-close
        onclick={onClose}
      >
        <XIcon />
      </IconButton>
    {/if}
  </div>
  {#if why}
    <p class="text-xs text-destructive">{why}</p>
  {/if}
  {#if note}
    <p class="text-xs text-muted-foreground">{note}</p>
  {/if}
  {#if transfer.retry}
    <div>
      <Button
        size="sm"
        variant="outline"
        class="roomy:min-h-touch"
        aria-label={m.shell_transfer_retry_name({ name })}
        onclick={transfer.retry}
      >
        {m.shell_transfer_retry()}
      </Button>
    </div>
  {/if}
  {#if stops && asking}
    <TransferAsk {onAnswer} />
  {:else if transfer.finishing}
    <progress class="h-1.5 w-full accent-primary" aria-label={label}></progress>
    <p class="text-xs text-muted-foreground">{m.shell_transfer_finishing_note()}</p>
  {:else if going}
    <progress
      class="h-1.5 w-full accent-primary"
      max={transfer.total || undefined}
      value={transfer.total ? transfer.done : undefined}
      aria-label={label}
    ></progress>
    {#if progress}
      <p class={['text-xs text-muted-foreground', !row && 'max-sm:hidden']}>{progress}</p>
    {/if}
  {/if}
</li>
