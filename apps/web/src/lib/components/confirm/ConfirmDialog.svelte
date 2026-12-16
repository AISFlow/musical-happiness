<!--
  Asks before something is done that the reader may not want: deleting a
  board, a property with its values, a view. The question and the word on
  the button are the caller's; "Cancel" is always the other choice and is
  first in Tab order while initial focus lands on the alertdialog itself.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import * as AlertDialog from '$lib/ui/alert-dialog/index.js';

  interface Props {
    open: boolean;
    title: string;
    /** What will happen, in a sentence. */
    description?: string;
    /** The word on the button that goes ahead, such as "Delete". */
    confirmLabel: string;
    /** Override for the safe cancel action label (defaults to translated Cancel). */
    cancelLabel?: string;
    /** Draws the button that goes ahead in the colour of danger. */
    destructive?: boolean;
    /** Locks confirmation and dismissal while an async destructive operation is running. */
    working?: boolean;
    onConfirm: () => void | Promise<void>;
    /**
     * Puts the focus somewhere once the dialog has closed, in place of where it
     * was before (which the confirmed action may have taken away).
     */
    focusAfter?: (() => HTMLElement | null | undefined) | undefined;
  }

  let {
    open = $bindable(),
    title,
    description,
    confirmLabel,
    cancelLabel,
    destructive = false,
    working = false,
    onConfirm,
    focusAfter,
  }: Props = $props();

  let confirming = $state(false);
  let content = $state<HTMLElement | null>(null);
  const busy = $derived(working || confirming);

  // Release focus before marking the exiting surface `aria-hidden` so it leaves
  // role queries immediately without triggering Chromium's `Blocked aria-hidden` warning.
  $effect(() => {
    if (!content) return;
    if (open) {
      content.removeAttribute('aria-hidden');
      return;
    }
    const active = document.activeElement;
    if (active instanceof HTMLElement && content.contains(active)) active.blur();
    content.setAttribute('aria-hidden', 'true');
  });

  async function confirm(): Promise<void> {
    if (busy) return;
    const result = onConfirm();
    if (result && typeof (result as PromiseLike<void>).then === 'function') {
      confirming = true;
      try {
        const [outcome] = await Promise.allSettled([result]);
        if (outcome.status === 'fulfilled') open = false;
      } finally {
        confirming = false;
      }
      return;
    }
    if (!working) open = false;
  }
</script>

<AlertDialog.Root
  bind:open={
    () => open,
    (next: boolean) => {
      if (!next && busy) return;
      open = next;
    }
  }
>
  <AlertDialog.Content
    bind:ref={content}
    data-testid={open ? 'confirm-dialog' : undefined}
    inert={!open || undefined}
    escapeKeydownBehavior={busy ? 'ignore' : 'close'}
    interactOutsideBehavior="ignore"
    onCloseAutoFocus={(event: Event) => {
      const target = focusAfter?.();
      if (target?.isConnected) {
        event.preventDefault();
        target.focus({ preventScroll: true });
      }
    }}
  >
    <AlertDialog.Header>
      <AlertDialog.Title>{title}</AlertDialog.Title>
      {#if description}
        <AlertDialog.Description>{description}</AlertDialog.Description>
      {/if}
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel disabled={busy} class="roomy:min-h-touch">
        {cancelLabel ?? m.shared_cancel()}
      </AlertDialog.Cancel>
      <AlertDialog.Action
        variant={destructive ? 'destructive' : 'default'}
        disabled={busy}
        aria-busy={busy ? 'true' : undefined}
        class="roomy:min-h-touch"
        onclick={() => {
          void confirm();
        }}
      >
        {confirmLabel}
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
