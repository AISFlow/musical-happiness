<!--
  Asks before something is done that the reader may not want: deleting a
  board, a property with its values, a view. The question and the word on
  the button are the caller's; "Cancel" is always the other choice and is
  where the focus starts.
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
    /** Locks confirmation while an async destructive operation is running. */
    working?: boolean;
    onConfirm: () => void;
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

  let cancelButton = $state<HTMLElement | null>(null);
</script>

<AlertDialog.Root bind:open>
  <AlertDialog.Content
    data-testid="confirm-dialog"
    onOpenAutoFocus={(event: Event) => {
      if (!cancelButton) return;
      event.preventDefault();
      cancelButton.focus({ preventScroll: true });
    }}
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
      <AlertDialog.Cancel bind:ref={cancelButton} disabled={working} class="roomy:min-h-touch">
        {cancelLabel ?? m.shared_cancel()}
      </AlertDialog.Cancel>
      <AlertDialog.Action
        variant={destructive ? 'destructive' : 'default'}
        disabled={working}
        aria-busy={working ? 'true' : undefined}
        class="roomy:min-h-touch"
        onclick={() => {
          if (working) return;
          open = false;
          onConfirm();
        }}
      >
        {confirmLabel}
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
